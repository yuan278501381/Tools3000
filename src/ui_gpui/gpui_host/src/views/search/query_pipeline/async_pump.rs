// ─────────────────────────────────────────────────────────────────────────────
// search/query_pipeline/async_pump.rs — 异步状态泵、远端配置与 Live Watch 轮询
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SearchAppView {
    // ── 异步队列推送与按需唤醒泵 ─────────────────────────────────────────────

    pub(in crate::views::search) fn push_async(queue: &Arc<Mutex<VecDeque<AsyncUiUpdate>>>, msg: AsyncUiUpdate) {
        if let Ok(mut q) = queue.lock() {
            q.push_back(msg);
        }
    }

    pub(in crate::views::search) fn ensure_async_pump(&mut self, cx: &mut Context<Self>) {
        if self.pump_active {
            return;
        }
        self.pump_active = true;
        cx.spawn(async move |this, cx| {
            let mut idle_ticks = 0u32;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                let mut had_work = false;
                let mut keep_running = false;
                let ok = this
                    .update(cx, |view, cx| {
                        had_work = view.drain_async_updates(cx);
                        if let Some(until) = view.calc_copied_until {
                            if Instant::now() >= until {
                                view.calc_copied_until = None;
                                view.calc_copied_label = None;
                                had_work = true;
                            } else {
                                keep_running = true;
                            }
                        }
                        if view.batch.as_ref().is_some_and(|b| b.busy)
                            || view.recycling
                            || view.inline_rename.as_ref().is_some_and(|edit| edit.saving)
                            || view.searching
                            || view.service_initializing
                            || view.progressive_scan.is_some()
                            || view.folder_picker_open
                            || view.settings_fetch_singleflight.is_in_flight()
                            || view.db_stats_fetch_in_flight
                            || view.live_watch_guard.has_any_in_flight(Instant::now())
                            || !view.icon_in_flight.is_empty()
                            || !view.viewport.pages_in_flight.is_empty()
                        {
                            keep_running = true;
                        }
                        if had_work {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
                if had_work || keep_running {
                    idle_ticks = 0;
                } else {
                    idle_ticks += 1;
                    // 空闲 1.6s 后自动休眠泵，保持 0% 后台 CPU
                    if idle_ticks >= 80 {
                        let _ = this.update(cx, |view, _| {
                            view.pump_active = false;
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    pub(in crate::views::search) fn drain_async_updates(&mut self, cx: &mut Context<Self>) -> bool {
        let drained: Vec<AsyncUiUpdate> = {
            let Ok(mut q) = self.async_queue.lock() else {
                return false;
            };
            if q.is_empty() {
                return false;
            }
            q.drain(..).collect()
        };

        let mut need_icon_prefetch = false;
        let mut need_settings_rerun = false;
        let mut need_db_stats_refresh = false;
        let mut next_progressive_slice: Option<(u64, String, &'static str, u64, u64, usize)> = None;
        let mut need_cold_retry_seq: Option<u64> = None;
        let mut need_cancel_heal_seq: Option<u64> = None;

        for msg in drained {
            match msg {
                AsyncUiUpdate::SettingsLoaded {
                    payload,
                    is_initial,
                } => {
                    if self.settings_fetch_singleflight.finish_and_take_pending() {
                        need_settings_rerun = true;
                    }
                    let was_initial_pending = !self.initial_settings_loaded;
                    self.initial_settings_loaded = true;
                    let prev_snap = RemoteSearchSyncSnapshot::capture(
                        &self.settings,
                        self.search_mode,
                        self.category,
                    );
                    let applied_launch_scope =
                        self.apply_remote_settings_payload(&payload, is_initial);
                    let next_snap = RemoteSearchSyncSnapshot::capture(
                        &self.settings,
                        self.search_mode,
                        self.category,
                    );
                    if prev_snap.seasonal != next_snap.seasonal {
                        self.seasonal_entrance_epoch = self.seasonal_entrance_epoch.wrapping_add(1);
                        self.sync_seasonal_motion_loop(cx);
                    }
                    if !self.settings.web_search.enabled {
                        self.active_web_engine_id = None;
                    }
                    if !self.settings.pinned_items.is_empty()
                        && self.settings.icon_style == "native"
                    {
                        self.prefetch_pinned_item_native_icons(cx);
                    }
                    if prev_snap.icon_style != next_snap.icon_style
                        && self.settings.icon_style == "native"
                    {
                        need_icon_prefetch = true;
                    }
                    // 严格遵守 DEMAND_START：窗口隐藏期间收到后台配置同步绝不唤醒搜索服务或发起全盘检索
                    if !self.window_visible {
                        cx.notify();
                        continue;
                    }
                    if (is_initial || was_initial_pending || applied_launch_scope)
                        && should_warmup_service_on_window_show(
                            &self.settings,
                            &self.query,
                            self.folder_scope.is_some(),
                            self.category,
                            self.search_mode,
                        ) {
                            request_search_service_warmup();
                        }
                    let is_bare_empty = self.query.trim().is_empty()
                        && self.folder_scope.is_none()
                        && self.category == "all";
                    if is_bare_empty && !self.settings.empty_query_show_all {
                        // Issue #318：无论首次加载还是后续热同步，只要配置为「快捷启动页」且当前裸空输入，
                        // 必须立即清空任何残余视口与列表并停留在快捷启动页。
                        if self.has_any_rows() || self.viewport.active || self.searching {
                            self.query_seq = self.query_seq.wrapping_add(1);
                            self.close_active_viewport_session();
                            self.results.clear();
                            self.elapsed_ms = 0;
                            self.searching = false;
                            self.service_initializing = false;
                            self.error_banner = None;
                            self.selected_idx = None;
                            self.vscroll_row_pos = 0.0;
                            self.var_vscroll_px = 0.0;
                        }
                        cx.notify();
                    } else if is_initial || was_initial_pending || applied_launch_scope {
                        let should_boot_search = applied_launch_scope
                            || (!self.has_any_rows()
                                && !self.searching
                                && (!self.query.trim().is_empty()
                                    || self.folder_scope.is_some()
                                    || self.category != "all"
                                    || self.settings.empty_query_show_all));
                        if should_boot_search
                            || (prev_snap.needs_requery(&next_snap)
                                && (!self.query.trim().is_empty()
                                    || self.folder_scope.is_some()
                                    || self.has_any_rows()
                                    || self.settings.empty_query_show_all))
                        {
                            self.trigger_search_internal(None, false, cx);
                        } else if prev_snap.needs_redraw(&next_snap) {
                            cx.notify();
                        }
                    } else if prev_snap.needs_requery(&next_snap)
                        && (!self.query.trim().is_empty()
                            || self.folder_scope.is_some()
                            || self.has_any_rows()
                            || self.settings.empty_query_show_all)
                    {
                        self.trigger_search_internal(None, false, cx);
                    } else if prev_snap.needs_redraw(&next_snap) {
                        cx.notify();
                    }
                }
                AsyncUiUpdate::PinnedLoaded(p) => {
                    self.pinned = p;
                    apply_local_window_topmost(p);
                }
                AsyncUiUpdate::DbStatsLoaded(val) => {
                    self.db_stats_fetch_in_flight = false;
                    self.apply_db_stats_payload(&val);
                }
                AsyncUiUpdate::HistoryLoaded(items) => {
                    self.search_history = items;
                }
                AsyncUiUpdate::DrivesLoaded(drives) => {
                    self.drives = drives;
                }
                AsyncUiUpdate::LocalInstantResults {
                    seq,
                    hits,
                    elapsed_ms,
                } => {
                    // 仅当主查询尚未返回时，用 0ms 本地瞬搜填充首屏消除空白转圈
                    if seq == self.query_seq
                        && self.main_query_arrived_for_seq < seq
                        && !hits.is_empty()
                    {
                        self.viewport.reset();
                        self.results = hits;
                        self.elapsed_ms = elapsed_ms;
                        if let Some(sel) = self.selected_idx
                            && sel >= self.results.len() {
                                self.selected_idx = None;
                            }
                        self.vscroll_row_pos = 0.0;
                        self.var_vscroll_px = 0.0;
                        need_icon_prefetch = true;
                    }
                }
                AsyncUiUpdate::ViewportOpened {
                    seq,
                    session_id,
                    session_mode,
                    total_matched,
                    total_indexed,
                    pinned_hits,
                    first_page,
                    elapsed_ms,
                    initializing,
                    busy,
                    error,
                    silent,
                } => {
                    let now_vp = Instant::now();
                    let ready_for_pending_live =
                        self.live_watch_guard.finish_viewport_open(seq, now_vp);
                    if silent {
                        self.last_live_refresh_at = now_vp;
                    }
                    if seq < self.query_seq {
                        if session_id != 0 && is_ipc_connected() {
                            call_rpc_fire_and_forget(
                                "search",
                                "search.closeViewport",
                                json!({ "sessionId": session_id }),
                            );
                        }
                        continue;
                    }
                    if !initializing
                        && !busy
                        && should_reject_viewport_open_for_empty_start_page(
                            &self.query,
                            self.folder_scope.is_some(),
                            self.category,
                            self.settings.empty_query_show_all,
                        )
                    {
                        self.service_initializing = false;
                        self.searching = false;
                        self.results.clear();
                        self.close_active_viewport_session();
                        if session_id != 0 && is_ipc_connected() {
                            call_rpc_fire_and_forget(
                                "search",
                                "search.closeViewport",
                                json!({ "sessionId": session_id }),
                            );
                        }
                        continue;
                    }
                    if total_indexed > 0 {
                        self.total_indexed = total_indexed;
                    }
                    if initializing || busy {
                        // 铁律：initializing/busy 尚未产出真实文件结果，绝不可提前置 main_query_arrived_for_seq，
                        // 否则随后到达的 0ms LocalInstantResults（应用/系统设置/书签）会被误吞！
                        self.service_initializing = initializing;
                        self.searching = true;
                        self.error_banner = None;
                        if !pinned_hits.is_empty() && !self.has_any_rows() {
                            self.viewport.reset();
                            self.results = pinned_hits;
                            need_icon_prefetch = true;
                        }
                        need_cold_retry_seq = Some(seq);
                        continue;
                    }
                    self.main_query_arrived_for_seq = seq;
                    self.cold_start_retry.reset();
                    self.service_initializing = false;
                    self.searching = false;
                    self.scan_progress = None;
                    self.progressive_scan = None;
                    self.content_scan_paused = None;
                    let had_error = error.is_some();
                    self.error_banner = error;
                    if !had_error && !self.db_stats_loaded {
                        need_db_stats_refresh = true;
                    }
                    self.results.clear();
                    self.elapsed_ms = elapsed_ms;

                    // 离线前缀（app:/b:/cmd:）全量在 page 0，按前端当前列排序对齐
                    let mut initial_page = first_page;
                    if session_id == 0 && !initial_page.is_empty() {
                        sort_hits(
                            &mut initial_page,
                            &self.settings.sort_field,
                            self.settings.sort_direction,
                            &self.prop_cache,
                        );
                    }
                    self.viewport.install_open(
                        session_id,
                        session_mode,
                        total_matched,
                        pinned_hits,
                        initial_page,
                    );
                    let total_now = self.total_row_count();
                    if !silent || total_now == 0 {
                        self.selected_idx = None;
                        self.vscroll_row_pos = 0.0;
                        self.var_vscroll_px = 0.0;
                    } else {
                        if let Some(sel) = self.selected_idx
                            && sel >= total_now {
                                self.selected_idx = Some(total_now - 1);
                            }
                        // 静默重开会话后若用户当前滚动位置不在第 0 页，立即预拉当前视口所在页，避免闪现空白骨架
                        let row_stride = table_row_stride(self.settings.density) as f64;
                        let vp_rows =
                            ((self.effective_table_content_height() as f64) / row_stride).max(1.0);
                        let max_top = ((total_now as f64) - vp_rows).max(0.0);
                        if self.vscroll_row_pos > max_top {
                            self.vscroll_row_pos = max_top;
                        }
                        let first_vis = self.vscroll_row_pos.floor() as usize;
                        let end_vis = first_vis
                            .saturating_add((vp_rows.ceil() as usize) + 2)
                            .min(total_now);
                        if first_vis >= VIEWPORT_PAGE_SIZE && first_vis < end_vis {
                            self.ensure_viewport_pages_loaded(first_vis..end_vis, cx);
                        }
                    }
                    need_icon_prefetch = true;
                    // 若本次在途期间累计了后台索引变更且此时已空闲满足节流，合并触发最多 1 次最新刷新
                    if ready_for_pending_live && !had_error {
                        self.try_dispatch_deferred_live_refresh(now_vp, cx);
                    }
                }
                AsyncUiUpdate::ViewportPageLoaded {
                    seq,
                    session_id,
                    page_idx,
                    total_matched,
                    items,
                    stale,
                } => {
                    // 即使 query_seq 已被后台静默刷新推进，若仍是当前活跃 session 的滞留页回包，也务必释放 in-flight 占位
                    if !self.viewport.active || self.viewport.session_id != session_id {
                        continue;
                    }
                    if seq != self.query_seq {
                        self.viewport.pages_in_flight.remove(&page_idx);
                        continue;
                    }
                    if stale {
                        self.viewport.pages_in_flight.remove(&page_idx);
                        if self.viewport.try_claim_stale_reopen(Instant::now()) {
                            self.trigger_search_internal(None, true, cx);
                        }
                        continue;
                    }
                    if total_matched > 0 {
                        self.viewport.tighten_service_total(total_matched);
                    }
                    let outcome = self.viewport.insert_page(page_idx, items);
                    if outcome == ViewportPageInsertOutcome::UnexpectedEmptyNonTail {
                        if self.viewport.try_claim_stale_reopen(Instant::now()) {
                            self.trigger_search_internal(None, true, cx);
                        }
                        continue;
                    }
                    // Bug #1 尾页精确收紧后同步钳位滚动位置与选中行，杜绝末尾灰色骨架占位
                    let total_now = self.total_row_count();
                    if let Some(sel) = self.selected_idx {
                        if total_now == 0 {
                            self.selected_idx = None;
                        } else if sel >= total_now {
                            self.selected_idx = Some(total_now - 1);
                        }
                    }
                    let row_stride = table_row_stride(self.settings.density) as f64;
                    let vp_rows =
                        ((self.effective_table_content_height() as f64) / row_stride).max(1.0);
                    let max_top = ((total_now as f64) - vp_rows).max(0.0);
                    if self.vscroll_row_pos > max_top {
                        self.vscroll_row_pos = max_top;
                    }
                    need_icon_prefetch = true;
                }
                AsyncUiUpdate::QueryResults {
                    seq,
                    hits,
                    elapsed_ms,
                    total_indexed,
                    initializing,
                    busy,
                    error,
                    has_more,
                    next_cursor,
                    plan_id,
                    total_candidates,
                    progressive_slice,
                    silent,
                } => {
                    if seq < self.query_seq {
                        continue;
                    }
                    if !initializing
                        && !busy
                        && should_reject_viewport_open_for_empty_start_page(
                            &self.query,
                            self.folder_scope.is_some(),
                            self.category,
                            self.settings.empty_query_show_all,
                        )
                    {
                        self.service_initializing = false;
                        self.searching = false;
                        self.results.clear();
                        self.close_active_viewport_session();
                        continue;
                    }
                    if total_indexed > 0 {
                        self.total_indexed = total_indexed;
                    }

                    if initializing || busy {
                        self.service_initializing = initializing;
                        self.searching = true;
                        self.error_banner = None;
                        if !hits.is_empty() && self.results.is_empty() {
                            self.results = hits;
                            need_icon_prefetch = true;
                        }
                        need_cold_retry_seq = Some(seq);
                        continue;
                    }

                    self.main_query_arrived_for_seq = seq;
                    self.cold_start_retry.reset();
                    self.service_initializing = false;
                    let had_error = error.is_some();
                    self.error_banner = error;
                    if !had_error && !self.db_stats_loaded {
                        need_db_stats_refresh = true;
                    }

                    if progressive_slice {
                        if let Some(ref mut ps) = self.progressive_scan {
                            if ps.seq == seq {
                                ps.accumulated_ms = ps.accumulated_ms.saturating_add(elapsed_ms);
                                if plan_id > 0 {
                                    ps.plan_id = plan_id;
                                }
                                if total_candidates > 0 {
                                    ps.total_candidates = total_candidates;
                                }
                                let mut added = 0usize;
                                for h in hits {
                                    let dedup_key = h.path.replace('/', "\\").to_lowercase();
                                    if ps.seen_paths.insert(dedup_key) {
                                        self.results.push(h);
                                        added += 1;
                                    }
                                }
                                if added > 0 {
                                    if self.settings.sort_field == "relevance" {
                                        sort_progressive_content_hits(&mut self.results);
                                    } else {
                                        sort_hits(
                                            &mut self.results,
                                            &self.settings.sort_field,
                                            self.settings.sort_direction,
                                            &self.prop_cache,
                                        );
                                    }
                                    need_icon_prefetch = true;
                                }
                                self.elapsed_ms = ps.accumulated_ms;
                                let hit_time_budget = ps.accumulated_ms >= 20_000;
                                let hit_candidate_budget = next_cursor >= 30_000;
                                let should_continue = has_more
                                    && next_cursor > ps.cursor
                                    && self.results.len() < ps.target_limit
                                    && !hit_time_budget
                                    && !hit_candidate_budget;
                                ps.cursor = next_cursor;
                                if should_continue {
                                    self.searching = true;
                                    self.content_scan_paused = None;
                                    if ps.total_candidates > 0 {
                                        self.scan_progress = Some((
                                            ps.cursor.min(ps.total_candidates),
                                            ps.total_candidates,
                                        ));
                                    }
                                    next_progressive_slice = Some((
                                        ps.seq,
                                        ps.backend_query.clone(),
                                        ps.mode,
                                        ps.cursor,
                                        ps.plan_id,
                                        ps.target_limit.saturating_sub(self.results.len()).max(1),
                                    ));
                                } else {
                                    self.searching = false;
                                    self.scan_progress = None;
                                    // 若仍有更多候选文件但触达单轮时间/数量软预算 -> 转为非阻断暂停态，支持一键「继续深扫」
                                    if has_more
                                        && next_cursor > 0
                                        && self.results.len() < ps.target_limit
                                        && (hit_time_budget || hit_candidate_budget)
                                    {
                                        self.content_scan_paused = Some(ContentScanPausedState {
                                            scanned: ps.cursor.min(ps.total_candidates.max(ps.cursor)),
                                            total: ps.total_candidates.max(ps.cursor),
                                            reason: if hit_time_budget {
                                                i18n::tr_zh_str("本轮扫描耗时已达 20s")
                                            } else {
                                                i18n::tr_zh_str("已深度扫描 3 万候选文件")
                                            },
                                            next_cursor: ps.cursor as usize,
                                            plan_id: ps.plan_id,
                                        });
                                    } else {
                                        self.progressive_scan = None;
                                        self.content_scan_paused = None;
                                    }
                                }
                            }
                        } else {
                            self.searching = false;
                            self.scan_progress = None;
                        }
                    } else {
                        self.searching = false;
                        self.scan_progress = None;
                        self.progressive_scan = None;
                        self.content_scan_paused = None;
                        let mut sorted_hits = hits;
                        sort_hits(
                            &mut sorted_hits,
                            &self.settings.sort_field,
                            self.settings.sort_direction,
                            &self.prop_cache,
                        );
                        let prev_selected_path = if silent {
                            self.selected_idx
                                .and_then(|i| self.results.get(i))
                                .map(|h| h.path.clone())
                        } else {
                            None
                        };
                        self.results = sorted_hits;
                        self.elapsed_ms = elapsed_ms;
                        if let Some(prev_path) = prev_selected_path {
                            self.selected_idx =
                                self.results.iter().position(|h| h.path == prev_path);
                        } else if !silent {
                            self.selected_idx = None;
                        } else if let Some(sel) = self.selected_idx
                            && sel >= self.results.len() {
                                self.selected_idx = None;
                            }
                        need_icon_prefetch = true;
                    }
                }
                AsyncUiUpdate::QueryCancelled { seq } => {
                    let _ = self.live_watch_guard.finish_viewport_open(seq, Instant::now());
                    // 仅当被取消的是当前最新活跃代际时才接管收尾与单次自愈，绝不让转圈态永久挂死
                    if seq == self.query_seq && (self.searching || self.progressive_scan.is_some()) {
                        self.searching = false;
                        self.service_initializing = false;
                        self.cold_start_retry.reset();
                        self.progressive_scan = None;
                        self.scan_progress = None;
                        let has_active_intent = !self.query.trim().is_empty()
                            || self.folder_scope.is_some()
                            || self.settings.empty_query_show_all;
                        if has_active_intent && self.cancel_heal_budget_seq != seq {
                            self.cancel_heal_budget_seq = seq;
                            need_cancel_heal_seq = Some(seq);
                        }
                    }
                }
                AsyncUiUpdate::IconsLoaded(entries) => {
                    for (k, img_opt) in entries {
                        self.icon_in_flight.remove(&k);
                        self.insert_icon_cache_lru(k, img_opt);
                    }
                }
                AsyncUiUpdate::IndexGeneration {
                    running,
                    ready,
                    generation,
                    total_indexed,
                } => {
                    self.live_watch_guard.finish_generation_poll();
                    if total_indexed > 0 {
                        self.total_indexed = total_indexed;
                    }
                    if running && ready {
                        if !self.db_stats_loaded {
                            need_db_stats_refresh = true;
                        }
                        let prev = self.last_index_generation;
                        self.last_index_generation = Some(generation);
                        if let Some(p) = prev {
                            let now_gen = Instant::now();
                            let eligible_for_live = self.is_live_refresh_eligible();
                            let throttle_ok =
                                now_gen.saturating_duration_since(self.last_live_refresh_at)
                                    >= self.live_refresh_min_interval();
                            if p != generation && eligible_for_live {
                                match self
                                    .live_watch_guard
                                    .on_generation_changed(now_gen, throttle_ok)
                                {
                                    LiveWatchGenerationAction::DispatchNow => {
                                        self.last_live_refresh_at = now_gen;
                                        self.trigger_search_internal(None, true, cx);
                                    }
                                    LiveWatchGenerationAction::DeferredUntilIdle => {}
                                }
                            } else if eligible_for_live
                                && throttle_ok
                                && self.live_watch_guard.has_dirty_pending()
                            {
                                self.try_dispatch_deferred_live_refresh(now_gen, cx);
                            }
                        }
                    }
                }
                AsyncUiUpdate::BatchFinished(result) => self.finish_batch(result, cx),
                AsyncUiUpdate::RecycleFinished(requested, result) => {
                    self.recycling = false;
                    match result {
                        Ok(Some(paths)) => {
                            let removed: HashSet<_> = paths.into_iter().collect();
                            self.results.retain(|hit| !removed.contains(&hit.path));
                            self.viewport.hide_recycled(&removed);
                            self.selection = batch::Selection::default();
                            self.selected_idx = None;
                            self.trigger_search_internal(None, true, cx);
                            self.action_notice = Some(if removed.len() == requested {
                                format!("✓ {}  ({})", i18n::t_str("search.recycled"), requested)
                            } else {
                                format!("{} / {}  ·  {}", removed.len(), requested, i18n::t_str("search.recycleFailed"))
                            });
                        }
                        Ok(None) => {}
                        Err(()) => self.action_notice = Some(i18n::t_str("search.recycleFailed")),
                    }
                }
                AsyncUiUpdate::RenameFinished {
                    old_path,
                    ok,
                    new_path,
                    new_name,
                    error,
                } => {
                    if let Some(edit) = &mut self.inline_rename
                        && edit.saving && edit.hit.path == old_path {
                            if ok {
                                self.inline_rename = None;
                                self.restore_query_focus = true;
                            } else {
                                edit.saving = false;
                            }
                        }
                    if ok {
                        if let Some(np) = new_path {
                            let apply_rename = |hit: &mut SearchHit| {
                                hit.name = new_name.clone();
                                hit.path = np.clone();
                                let pb = PathBuf::from(&np);
                                hit.parent_dir = pb
                                    .parent()
                                    .map(|p| p.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                if !hit.is_dir {
                                    hit.ext_label = pb
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .map(|e| e.to_ascii_uppercase())
                                        .unwrap_or_else(|| "FILE".into());
                                    hit.category = visual_category_for_ext(&hit.name, false);
                                }
                            };
                            for hit in &mut self.results {
                                if hit.path == old_path {
                                    apply_rename(hit);
                                    break;
                                }
                            }
                            self.viewport.update_path_in_cache(&old_path, apply_rename);
                        }
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "已重命名为：{{name}}",
                            &[("name", new_name.as_str())],
                        ));
                    } else {
                        let fallback_err = i18n::tr_zh_str("请检查文件占用");
                        let detail =
                            friendly_backend_error(error.as_deref().unwrap_or(fallback_err.as_str()));
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "重命名失败：{{detail}}",
                            &[("detail", detail.as_str())],
                        ));
                    }
                }
                AsyncUiUpdate::PropertiesBatchLoaded {
                    generation: _gen,
                    paths,
                    props,
                    values,
                } => {
                    self.prop_cache.finish_in_flight_batch(&paths, &props);
                    self.prop_cache.insert_batch(values, &paths, &props);
                }
                AsyncUiUpdate::PinnedBrowseFolderPicked(dir) => {
                    if let Some(norm) = normalize_folder_scope_path(&dir) {
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "已选择限定目录：{{path}}",
                            &[("path", norm.as_str())],
                        ));
                    }
                    // 由于此处无 &mut Window，将在下次 render 前同步到待填入字段
                    self.last_excluded_undo_path = None;
                    // 复用临时字段通过 render 写入 InputState（安全零 panic）
                    let picked = normalize_folder_scope_path(&dir).unwrap_or(dir);
                    if self.pinned_editor_modal.is_some() {
                        // 用剪贴/队列或专用字段同步；这里直接走 async_queue 专有状态在 render(window) 消费
                        self.action_notice = Some(format!("__PIN_FOLDER_PICKED__:{picked}"));
                    }
                }
                AsyncUiUpdate::LocalLaunchTargetPicked {
                    path,
                    relocate_item_id,
                } => {
                    let clean = path.trim().to_string();
                    if !clean.is_empty() {
                        if let Some(reloc_id) = relocate_item_id {
                            if let Some(item) =
                                self.settings.pinned_items.iter_mut().find(|p| p.id == reloc_id)
                            {
                                item.target = clean.clone();
                                item.is_directory = std::path::Path::new(&clean).is_dir();
                                item.kind = infer_pinned_item_kind(&clean, item.is_directory);
                                item.missing = false;
                                let title = item.title.clone();
                                self.persist_pinned_items(cx);
                                self.action_notice = Some(i18n::tr_zh_fmt_str(
                                    "已重新定位「{{name}}」的目标路径",
                                    &[("name", title.as_str())],
                                ));
                            }
                        } else if self.pinned_item_editor_modal.is_some() {
                            self.pending_pitem_target_from_picker = Some(clean);
                        }
                    }
                }
                AsyncUiUpdate::ScopeBrowseFolderPicked(dir) => {
                    self.folder_picker_open = false;
                    if let Some(norm) = normalize_folder_scope_path(&dir) {
                        self.pending_scope_from_picker = Some(norm);
                    }
                }
                AsyncUiUpdate::ExcludeBrowseFolderPicked(dir) => {
                    if let Some(norm) = normalize_folder_scope_path(&dir)
                        && !self
                            .settings
                            .custom_excluded_paths
                            .iter()
                            .any(|p| p.eq_ignore_ascii_case(&norm))
                        {
                            if self.settings.custom_excluded_paths.len() < EXCLUDED_PATHS_MAX_ITEMS
                            {
                                self.settings.custom_excluded_paths.push(norm.clone());
                                self.save_settings_patch(json!({
                                    "customExcludedPaths": self.settings.custom_excluded_paths
                                }));
                                self.action_notice = Some(i18n::tr_zh_fmt_str(
                                    "已添加排除目录：{{path}}",
                                    &[("path", norm.as_str())],
                                ));
                                self.trigger_search(cx);
                            } else {
                                let max_s = EXCLUDED_PATHS_MAX_ITEMS.to_string();
                                self.action_notice = Some(i18n::tr_zh_fmt_str(
                                    "最多支持添加 {{max}} 条自定义排除目录",
                                    &[("max", max_s.as_str())],
                                ));
                            }
                        }
                }
                AsyncUiUpdate::ActionNotice(note) => {
                    self.rebuilding_index = false;
                    self.action_notice = Some(note);
                }
                AsyncUiUpdate::OpenHitFinished {
                    name,
                    reveal,
                    ok,
                    not_found,
                } => self.finish_open_hit(name, reveal, ok, not_found),
                AsyncUiUpdate::MicroGuidesLoaded(store) => {
                    self.micro_guides = store;
                    if !self.search_home_guide_counted {
                        self.search_home_guide_counted = true;
                        let show = self
                            .micro_guides
                            .should_show(crate::views::micro_guide::TIP_SEARCH_HOME_MODE);
                        self.search_home_guide_visible = show;
                        if show {
                            let changed = self.micro_guides.record_use(
                                crate::views::micro_guide::TIP_SEARCH_HOME_MODE,
                                crate::views::micro_guide::DEFAULT_MICRO_GUIDE_GRADUATE_USES,
                            );
                            if changed {
                                crate::views::micro_guide::persist_micro_guide_tip(
                                    "search",
                                    crate::views::micro_guide::TIP_SEARCH_HOME_MODE,
                                    &self.micro_guides,
                                );
                            }
                        }
                    }
                }
                AsyncUiUpdate::GeneralSeasonalLoaded(val) => {
                    self.apply_general_seasonal_payload(&val, cx);
                }
            }
        }

        if need_settings_rerun {
            self.fetch_remote_settings(false, cx);
        }
        if need_db_stats_refresh {
            self.fetch_db_stats(cx);
        }
        if need_icon_prefetch {
            self.prefetch_visible_native_icons(cx);
        }
        if let Some((seq, backend_q, mode, cursor, plan_id, remaining)) = next_progressive_slice {
            self.dispatch_progressive_slice(seq, backend_q, mode, cursor, plan_id, remaining, cx);
        }
        if let Some(retry_seq) = need_cold_retry_seq {
            self.schedule_cold_start_retry(retry_seq, cx);
        }
        if let Some(heal_seq) = need_cancel_heal_seq {
            self.schedule_cancel_self_heal(heal_seq, cx);
        }
        true
    }

    // ── 远程配置、统计、历史、驱动器、Live Watch 拉取 ────────────────────────

    pub(in crate::views::search) fn fetch_micro_guides(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            if !self.search_home_guide_counted {
                self.search_home_guide_counted = true;
                self.search_home_guide_visible = self
                    .micro_guides
                    .should_show(crate::views::micro_guide::TIP_SEARCH_HOME_MODE);
            }
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        crate::views::micro_guide::fetch_micro_guides("search", move |store| {
            Self::push_async(&q, AsyncUiUpdate::MicroGuidesLoaded(store));
        });
    }

    pub(in crate::views::search) fn fetch_remote_settings(&mut self, is_initial: bool, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        if !self.settings_fetch_singleflight.begin_or_coalesce() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.getSettings", json!({}), move |val| {
            Self::push_async(
                &q,
                AsyncUiUpdate::SettingsLoaded {
                    payload: val,
                    is_initial,
                },
            );
        });
    }

    /// 将已解析的呼出默认范围（内置分类或常用搜索）套用到当前内存状态，并标记待同步输入框与占位符。
    /// 返回值：是否发生了需要触发或刷新检索的状态变更。
    pub(in crate::views::search) fn apply_resolved_default_launch_scope_state(
        &mut self,
        scope: &ResolvedDefaultLaunchScope,
    ) -> bool {
        match scope {
            ResolvedDefaultLaunchScope::Category(cat) => {
                let prev_cat = self.category;
                let had_scope = self.folder_scope.is_some();
                let had_query = !self.query.is_empty();
                self.folder_scope = None;
                self.query.clear();
                self.highlight_keywords.clear();
                self.calc_result = None;
                self.category = *cat;
                self.content_sub_scope = None;
                self.selected_idx = None;
                self.search_mode = canonical_backend_search_mode(&self.settings.default_search_mode);
                self.pending_sync_query_input_and_placeholder = true;
                prev_cat != *cat || had_scope || had_query || *cat != "all"
            }
            ResolvedDefaultLaunchScope::PinnedSearch(item) => {
                self.folder_scope = item.folder_scope.clone();
                self.search_mode = canonical_backend_search_mode(
                    item.search_mode
                        .as_deref()
                        .unwrap_or(self.settings.default_search_mode.as_str()),
                );
                self.category = resolved_pinned_search_category(item);
                self.content_sub_scope = None;
                self.query = item.query.clone();
                self.highlight_keywords = extract_highlight_keywords(&self.query);
                self.calc_result = eval_quick_calculator(&self.query);
                self.selected_idx = None;
                self.pending_sync_query_input_and_placeholder = true;
                true
            }
        }
    }

    pub(in crate::views::search) fn apply_remote_settings_payload(&mut self, val: &Value, is_initial: bool) -> bool {
        if !val.is_object() {
            return false;
        }
        if val.get("resolvedRegion").is_some() {
            if let Some(reg) = val
                .get("resolvedRegion")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                self.seasonal_region_code = reg.to_string();
            }
            self.region = tools3000_settings_model::region::RegionProfile::from_general(Some(val));
        }
        let prev_default_mode = self.settings.default_search_mode.clone();
        apply_remote_settings_to_struct(&mut self.settings, val);
        self.settings.empty_query_show_all = resolve_empty_query_show_all_with_override(
            self.settings.empty_query_show_all,
            &mut self.local_empty_query_override,
            Instant::now(),
        );

        if is_initial || self.settings.default_search_mode != prev_default_mode {
            self.search_mode = canonical_backend_search_mode(&self.settings.default_search_mode);
        } else if self.search_mode == "both" && self.settings.default_search_mode == "name" {
            // 同步一次性迁移后的极速默认模式
            self.search_mode = "name";
        }

        let mut applied_launch_scope = false;
        if self.window_visible && self.pending_apply_default_scope_on_settings_sync {
            self.pending_apply_default_scope_on_settings_sync = false;
            let resolved = resolve_default_launch_scope(&self.settings);
            let eligible_to_apply = match &self.last_applied_launch_scope {
                None => should_apply_default_launch_scope(
                    false,
                    false,
                    &self.query,
                    self.folder_scope.as_deref(),
                    self.active_web_engine_id.is_some(),
                ),
                Some(prev_scope) if prev_scope == &resolved => false,
                Some(ResolvedDefaultLaunchScope::Category(prev_cat)) => {
                    self.active_web_engine_id.is_none()
                        && self.query.trim().is_empty()
                        && self.folder_scope.is_none()
                        && self.category == *prev_cat
                }
                Some(ResolvedDefaultLaunchScope::PinnedSearch(prev_item)) => {
                    self.active_web_engine_id.is_none()
                        && self.query == prev_item.query
                        && self.folder_scope == prev_item.folder_scope
                        && self.category == resolved_pinned_search_category(prev_item)
                }
            };
            if eligible_to_apply {
                applied_launch_scope = self.apply_resolved_default_launch_scope_state(&resolved);
                self.last_applied_launch_scope = Some(resolved);
            }
        }

        // 若当前选中分类已被用户隐藏，自动安全回退到「全部」
        if self.category != "all"
            && self
                .settings
                .hidden_categories
                .iter()
                .any(|h| h.eq_ignore_ascii_case(self.category))
        {
            self.category = "all";
            self.content_sub_scope = None;
        }
        applied_launch_scope
    }

    pub(in crate::views::search) fn fetch_pinned_state(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.isPinned", json!({}), move |val| {
            if let Some(pinned) = val.get("pinned").and_then(Value::as_bool) {
                Self::push_async(&q, AsyncUiUpdate::PinnedLoaded(pinned));
            }
        });
    }

    pub(in crate::views::search) fn fetch_db_stats(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() || self.db_stats_fetch_in_flight {
            return;
        }
        self.db_stats_fetch_in_flight = true;
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.getDbStats", json!({}), move |val| {
            Self::push_async(&q, AsyncUiUpdate::DbStatsLoaded(val));
        });
    }

    pub(in crate::views::search) fn apply_db_stats_payload(&mut self, val: &Value) {
        if !val.is_object() {
            return;
        }
        if val.get("success").and_then(Value::as_bool) == Some(false)
            || val.get("ok").and_then(Value::as_bool) == Some(false)
        {
            return;
        }
        let has_record_count = val.get("totalRecords").is_some()
            || val.get("totalFiles").is_some()
            || val.get("totalIndexedFiles").is_some();
        let total = parse_u64_field(val, "totalRecords")
            .max(parse_u64_field(val, "totalFiles"))
            .max(parse_u64_field(val, "totalIndexedFiles"));
        let indexing = val
            .get("indexing")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let rebuild_in_progress = val
            .get("rebuildInProgress")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if has_record_count {
            self.db_stats_loaded = true;
            if total > 0 || (!indexing && !rebuild_in_progress) {
                self.db_stats.total_records = total;
                self.total_indexed = total;
            }
        }
        let vol = parse_u64_field(val, "volumeCount");
        if vol > 0 {
            self.db_stats.volume_count = vol;
        }
        self.db_stats.indexing = indexing;
        self.db_stats.rebuild_in_progress = rebuild_in_progress;
        self.db_stats.phase = val
            .get("phase")
            .and_then(Value::as_str)
            .unwrap_or("idle")
            .to_string();
        self.db_stats.current_drive = val
            .get("currentDrive")
            .or_else(|| val.get("activeDrive"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.db_stats.scanned_records = parse_u64_field(val, "scannedRecords");
        self.db_stats.estimated_records = parse_u64_field(val, "estimatedRecords");
        self.db_stats.progress_percent = val
            .get("progressPercent")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let db_sz = parse_u64_field(val, "dbSize")
            .max(parse_u64_field(val, "snapshotSize"))
            .max(parse_u64_field(val, "indexSizeBytes"));
        if db_sz > 0 {
            self.db_stats.db_size_bytes = db_sz;
        }
        if let Some(arr) = val.get("excludedDrives").and_then(Value::as_array) {
            self.db_stats.excluded_drives = arr.iter().filter_map(Value::as_str).filter_map(super::model::normalize_exclude_volume_key).collect();
        }
    }

    pub(in crate::views::search) fn fetch_search_history(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc(
            "search",
            "search.getSearchHistory",
            json!({ "limit": SEARCH_HISTORY_MAX_ITEMS }),
            move |val| {
                let Some(arr) = val.get("history").and_then(Value::as_array) else {
                    return;
                };
                let mut items: Vec<SearchHistoryItem> = arr
                    .iter()
                    .filter_map(|item| {
                        let term = item
                            .get("search")
                            .or_else(|| item.get("query"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())?
                            .to_string();
                        let count = parse_u64_field(item, "searchCount").max(1);
                        let date = parse_u64_field(item, "lastSearchDate");
                        Some(SearchHistoryItem {
                            search: term,
                            search_count: count,
                            last_search_date: date,
                        })
                    })
                    .collect();
                if items.iter().any(|it| it.last_search_date > 0) {
                    items.sort_by(|a, b| {
                        b.last_search_date
                            .cmp(&a.last_search_date)
                            .then_with(|| b.search_count.cmp(&a.search_count))
                    });
                }
                items.truncate(SEARCH_HISTORY_MAX_ITEMS);
                Self::push_async(&q, AsyncUiUpdate::HistoryLoaded(items));
            },
        );
    }

    pub(in crate::views::search) fn fetch_system_drives(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.getDrives", json!({}), move |val| {
            let arr = val
                .as_array()
                .or_else(|| val.get("drives").and_then(Value::as_array));
            let Some(arr) = arr else {
                return;
            };
            let drives: Vec<DriveInfo> = arr
                .iter()
                .filter_map(|d| {
                    let letter = d
                        .get("letter")
                        .and_then(Value::as_str)?
                        .trim()
                        .to_ascii_uppercase();
                    if letter.is_empty() {
                        return None;
                    }
                    Some(DriveInfo {
                        letter,
                        volume_label: d
                            .get("volumeLabel")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        file_system: d
                            .get("fileSystem")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        total_bytes: parse_u64_field(d, "totalBytes"),
                        free_bytes: parse_u64_field(d, "freeBytes"),
                    })
                })
                .collect();
            Self::push_async(&q, AsyncUiUpdate::DrivesLoaded(drives));
        });
    }

    pub(in crate::views::search) fn live_refresh_min_interval(&self) -> Duration {
        let is_large_viewport = self.viewport.active && self.viewport.service_total > 10_000;
        if is_large_viewport {
            Duration::from_secs(30)
        } else {
            Duration::from_secs(6)
        }
    }

    pub(in crate::views::search) fn is_live_refresh_eligible(&self) -> bool {
        // 当用户正在向下翻阅列表、拖拽滚动条或已选中条目时，绝不静默重开服务端会话抽走脚下分页！
        let user_browsing_deep = self.vscroll_row_pos > 1.0
            || self.vscroll_drag.is_some()
            || self.selected_idx.is_some();
        !user_browsing_deep
            && self.window_visible
            && self.settings.live_refresh_enabled
            && (!self.query.trim().is_empty()
                || self.settings.empty_query_show_all
                || self.category != "all")
            && !self.searching
            && !self.service_initializing
            && self.context_menu.is_none()
            && self.inline_rename.is_none()
            && !is_effective_content_search(&self.query, self.category, self.search_mode)
            && !is_local_only_prefix_query(&self.query, self.category)
    }

    pub(in crate::views::search) fn try_dispatch_deferred_live_refresh(
        &mut self,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.live_watch_guard.has_dirty_pending()
            || self.live_watch_guard.has_viewport_open_in_flight(now)
            || !self.is_live_refresh_eligible()
            || now.saturating_duration_since(self.last_live_refresh_at)
                < self.live_refresh_min_interval()
        {
            return false;
        }
        if self.live_watch_guard.consume_dirty_pending() {
            self.last_live_refresh_at = now;
            self.trigger_search_internal(None, true, cx);
            return true;
        }
        false
    }

    pub(in crate::views::search) fn start_live_watch_loop(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(LIVE_WATCH_INTERVAL_MS))
                    .await;
                let mut should_poll = false;
                let mut queue_opt = None;
                let ok = this
                    .update(cx, |view, cx| {
                        let now = Instant::now();
                        let visible =
                            view.window_visible && is_own_window_visible(SEARCH_WINDOW_TITLE);
                        if !visible && !view.warm_trimmed_after_hide
                            && let Some(since) = view.hidden_at
                                && since.elapsed() >= Duration::from_secs(SEARCH_HIDE_WARM_TRIM_SECS) {
                                    view.trim_warm_hidden_caches(cx);
                                }
                        if visible && view.try_dispatch_deferred_live_refresh(now, cx) {
                            return;
                        }
                        if visible
                            && view.settings.live_refresh_enabled
                            && (!view.query.trim().is_empty()
                                || view.settings.empty_query_show_all)
                            && !view.searching
                            && !view.service_initializing
                            && view.context_menu.is_none()
                            && view.inline_rename.is_none()
                            && !is_effective_content_search(
                                &view.query,
                                view.category,
                                view.search_mode,
                            )
                            && !is_local_only_prefix_query(&view.query, view.category)
                            && view.live_watch_guard.begin_generation_poll(now)
                        {
                            should_poll = true;
                            queue_opt = Some(view.async_queue.clone());
                            view.ensure_async_pump(cx);
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
                if should_poll
                    && let Some(q) = queue_opt {
                        call_rpc("search", "search.getIndexGeneration", json!({}), move |val| {
                            let running =
                                val.get("running").and_then(Value::as_bool).unwrap_or(false);
                            let ready = val.get("ready").and_then(Value::as_bool).unwrap_or(false);
                            let generation = parse_u64_field(&val, "indexGeneration");
                            let total_indexed = parse_u64_field(&val, "totalIndexedFiles");
                            Self::push_async(
                                &q,
                                AsyncUiUpdate::IndexGeneration {
                                    running,
                                    ready,
                                    generation,
                                    total_indexed,
                                },
                            );
                        });
                    }
            }
        })
        .detach();
    }

}
