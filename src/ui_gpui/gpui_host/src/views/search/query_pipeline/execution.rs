// ─────────────────────────────────────────────────────────────────────────────
// search/query_pipeline/execution.rs — 图标微批预取、查询构建与渐进检索执行
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SearchAppView {
    // ── 图标微批拉取 (search.batchGetIcons) ──────────────────────────────────

    pub(in crate::views::search) fn prefetch_visible_native_icons(&mut self, cx: &mut Context<Self>) {
        let start = self.vscroll_row_pos.floor() as usize;
        let end = start.saturating_add(ICON_BATCH_MAX_ITEMS).min(self.total_row_count());
        self.prefetch_native_icons_for_range(start..end, cx);
    }

    pub(in crate::views::search) fn prefetch_native_icons_for_range(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let total_rows = self.total_row_count();
        if !is_ipc_connected() || self.settings.icon_style != "native" || total_rows == 0 {
            return;
        }
        let start = range.start.saturating_sub(8);
        let end = range.end.saturating_add(12).min(total_rows);
        if start >= end {
            return;
        }
        let mut batch = Vec::new();
        let mut requested_keys = Vec::new();
        for idx in start..end {
            if batch.len() >= ICON_BATCH_MAX_ITEMS {
                break;
            }
            let Some(hit) = self.hit_at(idx) else {
                continue;
            };
            let key = &hit.icon_cache_key;
            if self.icon_cache.contains_key(key)
                || self.icon_in_flight.contains(key)
                || requested_keys.contains(key)
            {
                continue;
            }
            requested_keys.push(key.clone());
            let mut item = json!({
                "key": key,
                "ext": hit.icon_ext,
                "isDirectory": hit.is_dir,
                "resultType": hit.result_type,
            });
            if let Some(ref p) = hit.icon_request_path {
                item["path"] = json!(p);
            }
            if let Some(ref bs) = hit.browser_source {
                item["browserSource"] = json!(bs);
            }
            batch.push(item);
        }
        if batch.is_empty() {
            return;
        }
        for k in &requested_keys {
            self.icon_in_flight.insert(k.clone());
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc(
            "search",
            "search.batchGetIcons",
            json!({ "items": batch }),
            move |val| {
                let mut decoded = Vec::new();
                if let Some(icons_obj) = val.get("icons").and_then(Value::as_object) {
                    for k in &requested_keys {
                        if let Some(raw_uri) = icons_obj.get(k).and_then(Value::as_str) {
                            decoded.push((k.clone(), decode_icon_data_uri(raw_uri)));
                        } else {
                            decoded.push((k.clone(), None));
                        }
                    }
                } else {
                    for k in requested_keys {
                        decoded.push((k, None));
                    }
                }
                Self::push_async(&q, AsyncUiUpdate::IconsLoaded(decoded));
            },
        );
    }

    // ── 48+ Windows Shell 扩展属性视口惰性微批拉取 (search.batchGetProperties) ──

    pub(in crate::views::search) fn prefetch_extended_properties_for_range(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            return;
        }
        let active_props = self.columns_config.active_backend_property_ids();
        if active_props.is_empty() {
            return;
        }
        let total_rows = self.total_row_count();
        if total_rows == 0 {
            return;
        }
        let start = range.start.saturating_sub(4);
        let end = range.end.saturating_add(8).min(total_rows);
        let mut items_json = Vec::new();
        let mut req_paths = Vec::new();
        for idx in start..end {
            if items_json.len() >= PROPERTY_BATCH_MAX_FILES {
                break;
            }
            let Some(hit) = self.hit_at(idx) else {
                continue;
            };
            if hit.result_type != "file"
                && hit.result_type != "app"
                && hit.result_type != "shortcut"
            {
                continue;
            }
            let needs_any = active_props
                .iter()
                .any(|p| !self.prop_cache.is_cached_or_in_flight(&hit.path, p));
            if !needs_any {
                continue;
            }
            req_paths.push(hit.path.clone());
            items_json.push(json!({
                "path": hit.path,
                "isDirectory": hit.is_dir,
                "size": hit.size_bytes,
                "lastWriteTime": hit.last_write_time,
            }));
        }
        if items_json.is_empty() {
            return;
        }
        for p in &req_paths {
            for prop in &active_props {
                self.prop_cache.mark_in_flight(p, prop);
            }
        }
        self.prop_cache.request_gen = self.prop_cache.request_gen.wrapping_add(1);
        let generation = self.prop_cache.request_gen;
        let q = self.async_queue.clone();
        let props_clone = active_props.clone();
        self.ensure_async_pump(cx);
        call_rpc(
            "search",
            "search.batchGetProperties",
            json!({
                "requestGen": generation,
                "properties": active_props,
                "items": items_json,
            }),
            move |val| {
                let mut parsed: HashMap<String, HashMap<String, PropertyCellValue>> =
                    HashMap::new();
                if let Some(vals_obj) = val.get("values").and_then(Value::as_object) {
                    for (path_k, prop_map_val) in vals_obj {
                        let Some(pm) = prop_map_val.as_object() else {
                            continue;
                        };
                        let mut cell_map = HashMap::new();
                        for (pid, cv) in pm {
                            if let Some(co) = cv.as_object() {
                                let d = co
                                    .get("d")
                                    .or_else(|| co.get("display"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let n = co.get("n").or_else(|| co.get("num")).and_then(Value::as_f64);
                                cell_map.insert(pid.clone(), PropertyCellValue { display: d, sort_number: n });
                            } else if let Some(s) = cv.as_str() {
                                cell_map.insert(
                                    pid.clone(),
                                    PropertyCellValue {
                                        display: s.to_string(),
                                        sort_number: None,
                                    },
                                );
                            }
                        }
                        parsed.insert(path_k.clone(), cell_map);
                    }
                }
                Self::push_async(
                    &q,
                    AsyncUiUpdate::PropertiesBatchLoaded {
                        generation,
                        paths: req_paths,
                        props: props_clone,
                        values: parsed,
                    },
                );
            },
        );
    }

    // ── 核心检索引擎（0ms 瞬搜快轨 + 渐进流式全文 + 冷启动自动重试）────────────

    pub(in crate::views::search) fn build_query_payload(
        &self,
        backend_query: &str,
        mode: &str,
        limit: u64,
        progressive: bool,
        cursor: u64,
        plan_id: u64,
    ) -> Value {
        let mut excludes: Vec<String> = Vec::new();
        if self.settings.exclude_git_and_modules {
            for def in [
                "$Recycle.Bin",
                "System Volume Information",
                "node_modules",
                ".git",
                "__pycache__",
            ] {
                excludes.push(def.to_string());
            }
        }
        for custom in &self.settings.custom_excluded_paths {
            if !custom.is_empty() && !excludes.iter().any(|e| e.eq_ignore_ascii_case(custom)) {
                excludes.push(custom.clone());
            }
        }
        for rule in &self.settings.custom_excluded_file_patterns {
            let encoded = encode_file_exclusion_for_service(rule);
            if !encoded.is_empty() && !excludes.iter().any(|e| e.eq_ignore_ascii_case(&encoded)) {
                excludes.push(encoded);
            }
        }

        let effective_match_path =
            self.settings.match_path || query_requests_path_match(backend_query);

        let mut payload = json!({
            "query": backend_query,
            "queryId": self.query_seq,
            "searchMode": mode,
            "pinyinEnabled": self.settings.pinyin_enabled,
            "matchPath": effective_match_path,
            "caseSensitive": self.settings.case_sensitive,
            "excludeHidden": self.settings.exclude_hidden,
            "excludeSystem": self.settings.exclude_system,
            "excludeSystemMetadata": self.settings.exclude_system_metadata,
            "rankingProfile": self.settings.ranking_profile,
            "resultTypeOrder": self.settings.result_type_order,
            "disabledResultTypes": self.settings.disabled_result_types,
            "enableAppsAndCommands": self.settings.enable_apps_and_commands,
            "includeBookmarks": self.settings.include_bookmarks,
            "limit": limit,
        });
        if !self.settings.enabled_drives.is_empty() {
            payload["drives"] = json!(self.settings.enabled_drives);
        }
        if !excludes.is_empty() {
            payload["excludes"] = json!(excludes);
        }
        if !self.settings.custom_content_formats.is_empty() {
            payload["contentCustomExts"] = json!(self.settings.custom_content_formats);
        }
        if !self.settings.disabled_content_formats.is_empty() {
            payload["contentDisabledExts"] = json!(self.settings.disabled_content_formats);
        }
        if progressive {
            payload["progressive"] = json!(true);
            payload["cursor"] = json!(cursor);
            if plan_id > 0 {
                payload["planId"] = json!(plan_id);
            }
        }
        payload
    }

    pub(in crate::views::search) fn effective_result_limit_for_mode(&self, is_content: bool) -> u64 {
        if is_content {
            if self.settings.max_results == 0 {
                DEFAULT_CONTENT_QUERY_LIMIT
            } else {
                self.settings.max_results.clamp(20, 2000)
            }
        } else if self.settings.max_results == 0 {
            // 传 0 由 C++ SearchPlugin 自动放开至 Everything 级 10,000 条（配 GPUI uniform_list O(1) 虚拟化零卡顿）
            0
        } else {
            self.settings.max_results.clamp(20, DEFAULT_UNLIMITED_QUERY_LIMIT)
        }
    }

    pub(in crate::views::search) fn stop_active_search(&mut self, cx: &mut Context<Self>) {
        let was_running = self.searching || self.progressive_scan.is_some();
        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        self.query_seq = self.query_seq.wrapping_add(1);
        self.searching = false;
        self.service_initializing = false;
        self.cold_start_retry.reset();
        self.progressive_scan = None;
        self.content_scan_paused = None;
        self.scan_progress = None;
        self.live_watch_guard.clear_dirty_pending();
        if was_running && is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.cancel", json!({}));
        }
        cx.notify();
    }

    pub(in crate::views::search) fn schedule_debounced_search(&mut self, cx: &mut Context<Self>) {
        let q = self.query.trim().to_string();
        let is_content_only = self.search_mode == "content" || self.category == "content";
        // 计算器与高亮词 0ms 瞬时响应，绝不等待防抖
        self.calc_result = if is_content_only && !q.starts_with('=') && !q.starts_with('\u{FF1D}')
        {
            None
        } else {
            eval_quick_calculator(&q)
        };
        self.highlight_keywords = extract_highlight_keywords(&q);

        let mode = if self.category == "content" {
            "content"
        } else {
            canonical_backend_search_mode(self.search_mode)
        };
        let backend_q = compose_backend_query(
            &q,
            self.category,
            self.folder_scope.as_deref(),
            self.content_sub_scope,
        );
        let delay_ms = resolve_search_debounce_ms(&backend_q, self.category, mode);
        if delay_ms == 0 {
            self.trigger_search(cx);
            return;
        }

        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        let my_debounce = self.debounce_seq;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.debounce_seq == my_debounce {
                    view.trigger_search(cx);
                }
            });
        })
        .detach();
    }

    pub(in crate::views::search) fn schedule_cancel_self_heal(&mut self, cancelled_seq: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(45))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.query_seq == cancelled_seq
                    && view.window_visible
                    && (!view.query.trim().is_empty()
                        || view.folder_scope.is_some()
                        || view.settings.empty_query_show_all)
                {
                    view.trigger_search_internal(None, false, cx);
                }
            });
        })
        .detach();
    }

    pub(in crate::views::search) fn build_viewport_open_payload(&self, backend_query: &str) -> Value {
        compose_viewport_open_payload(&self.settings, self.query_seq, backend_query)
    }

    pub(in crate::views::search) fn trigger_search(&mut self, cx: &mut Context<Self>) {
        self.trigger_search_internal(None, false, cx);
    }

    pub(in crate::views::search) fn trigger_search_internal(
        &mut self,
        retry_started: Option<Instant>,
        silent: bool,
        cx: &mut Context<Self>,
    ) {
        self.selection = batch::Selection::default();
        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        // 处于显式网页搜索引擎胶囊态时跳过本地文件服务查询，零磁盘/管道开销
        if self.active_web_engine_id.is_some() {
            self.searching = false;
            self.progressive_scan = None;
            self.content_scan_paused = None;
            self.scan_progress = None;
            self.calc_result = None;
            self.error_banner = None;
            cx.notify();
            return;
        }
        let q = self.query.trim().to_string();
        let is_content_only = self.search_mode == "content" || self.category == "content";
        self.calc_result = if is_content_only && !q.starts_with('=') && !q.starts_with('\u{FF1D}')
        {
            None
        } else {
            eval_quick_calculator(&q)
        };
        self.highlight_keywords = extract_highlight_keywords(&q);

        let was_running = self.searching || self.progressive_scan.is_some();
        self.progressive_scan = None;
        self.content_scan_paused = None;
        self.scan_progress = None;

        let mode = if self.category == "content" {
            "content"
        } else {
            canonical_backend_search_mode(self.search_mode)
        };
        self.query_seq = self.query_seq.wrapping_add(1);
        let my_seq = self.query_seq;
        if retry_started.is_none() {
            self.cold_start_retry.reset();
            if !silent {
                self.action_notice = None;
            }
        }

        let mut backend_q = compose_backend_query(
            &q,
            self.category,
            self.folder_scope.as_deref(),
            self.content_sub_scope,
        );
        // 显式点选任意文件分类标签（文档/图片/代码/视频/音频/压缩包/文件夹）时始终列出该分类全量文件，
        // 即使关闭「空输入显示全盘文件」也能点击分类即见完整列表
        if backend_q.is_empty()
            && self.folder_scope.is_none()
            && self.category != "all"
            && self.category != "content"
            && let Some(spec) = SEARCH_CATEGORIES.iter().find(|c| c.id == self.category)
                && !spec.prefix.is_empty() {
                    backend_q = spec.prefix.to_string();
                }

        let is_content = is_effective_content_search(&backend_q, self.category, mode);
        let is_explicit_calc =
            (q.starts_with('=') || q.starts_with('\u{FF1D}')) && self.calc_result.is_some();
        let needs_file_service = query_requires_file_service(
            &self.settings,
            &q,
            &backend_q,
            self.category,
            mode,
            self.folder_scope.is_some(),
            is_explicit_calc,
        );
        let empty_browse_enabled =
            backend_q.is_empty() && !is_content && self.settings.empty_query_show_all && needs_file_service;
        let next_will_query_service = (!backend_q.is_empty() && !is_explicit_calc) || empty_browse_enabled;

        // 仅在真正清空回经典首页且此前有在途查询时发送显式 search.cancel；
        // 非空或全量浏览新查询交由服务端 issueServerEpoch 原子顶替旧查询，杜绝 detached cancel 竞态误杀！
        if should_dispatch_explicit_cancel_before_query(was_running, !next_will_query_service)
            && retry_started.is_none()
            && is_ipc_connected()
        {
            call_rpc_fire_and_forget("search", "search.cancel", json!({}));
        }

        if is_ipc_connected() {
            if !next_will_query_service {
                self.close_active_viewport_session();
                self.results.clear();
                self.elapsed_ms = 0;
                self.searching = false;
                self.service_initializing = false;
                self.error_banner = None;
                self.selected_idx = None;
                self.vscroll_row_pos = 0.0;
                self.var_vscroll_px = 0.0;
                cx.notify();
                return;
            }

            if !silent {
                self.searching = true;
            }
            if retry_started.is_some() {
                self.service_initializing = true;
                self.error_banner = None;
            }

            let limit = self.effective_result_limit_for_mode(is_content);

            // 1. 0ms 瞬搜快轨：仅当后续确需等待全盘文件服务时并发先出本地高置信应用/书签；
            // 纯本地免服务模式直接由 openViewport local_offline 单次 0ms 返回完整结果，无需双发
            if !silent
                && needs_file_service
                && !is_content
                && self.folder_scope.is_none()
                && self.category == "all"
                && !has_search_scope_prefix(&q)
                && q.chars().count() >= 2
            {
                let q_slot = self.async_queue.clone();
                let raw_q = q.clone();
                call_rpc(
                    "search",
                    "search.queryLocalInstant",
                    json!({
                        "query": raw_q,
                        "rankingProfile": self.settings.ranking_profile,
                        "resultTypeOrder": self.settings.result_type_order,
                        "disabledResultTypes": self.settings.disabled_result_types,
                        "enableAppsAndCommands": self.settings.enable_apps_and_commands,
                        "includeBookmarks": self.settings.include_bookmarks,
                    }),
                    move |val| {
                        let elapsed_ms = parse_u64_field(&val, "elapsedMs");
                        let hits: Vec<SearchHit> = val
                            .get("results")
                            .and_then(Value::as_array)
                            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
                            .unwrap_or_default();
                        if !hits.is_empty() {
                            Self::push_async(
                                &q_slot,
                                AsyncUiUpdate::LocalInstantResults {
                                    seq: my_seq,
                                    hits,
                                    elapsed_ms,
                                },
                            );
                        }
                    },
                );
            }

            // 2. 主检索引擎路由：全文/混合走渐进流式 search.query；文件名与空输入全盘浏览走全规模自适应虚拟视口 search.openViewport
            if is_content {
                self.close_active_viewport_session();
                self.results.clear();
                self.selected_idx = None;
                self.vscroll_row_pos = 0.0;
                self.var_vscroll_px = 0.0;
                self.progressive_scan = Some(ProgressiveScanState {
                    seq: my_seq,
                    backend_query: backend_q.clone(),
                    mode,
                    cursor: 0,
                    plan_id: 0,
                    total_candidates: 0,
                    accumulated_ms: 0,
                    target_limit: limit as usize,
                    seen_paths: HashSet::new(),
                });
                self.dispatch_progressive_slice(
                    my_seq,
                    backend_q,
                    mode,
                    0,
                    0,
                    limit as usize,
                    cx,
                );
            } else {
                // 空查询全量浏览（如开启「未输入时显示全部文件」）耗时可能较长，非静默触发前
                // 先 0ms 释放旧虚拟视口并清空旧结果以立即切入加载态，绝不滞留上一次搜索结果
                if !silent && backend_q.is_empty() {
                    self.close_active_viewport_session();
                    self.results.clear();
                    self.selected_idx = None;
                    self.vscroll_row_pos = 0.0;
                    self.var_vscroll_px = 0.0;
                    self.elapsed_ms = 0;
                }
                let payload = self.build_viewport_open_payload(&backend_q);
                let q_slot = self.async_queue.clone();
                self.live_watch_guard
                    .begin_viewport_open(my_seq, Instant::now());
                self.ensure_async_pump(cx);
                call_rpc("search", "search.openViewport", payload, move |val| {
                    Self::handle_viewport_open_rpc_response(val, my_seq, silent, &q_slot);
                });
            }
            cx.notify();
        } else {
            self.viewport.reset();
            let started = Instant::now();
            self.searching = false;
            self.service_initializing = false;
            if q.is_empty() && self.folder_scope.is_none() {
                self.results.clear();
            } else {
                let mut hits = standalone_local_scan(
                    &q,
                    self.folder_scope.as_deref(),
                    self.category,
                    if self.settings.max_results == 0 {
                        1000
                    } else {
                        self.settings.max_results.clamp(20, 2000) as usize
                    },
                );
                sort_hits(
                    &mut hits,
                    &self.settings.sort_field,
                    self.settings.sort_direction,
                    &self.prop_cache,
                );
                self.results = hits;
            }
            self.elapsed_ms = started.elapsed().as_millis() as u64;
            self.error_banner = None;
            self.selected_idx = None;
            self.vscroll_row_pos = 0.0;
            self.var_vscroll_px = 0.0;
            cx.notify();
        }
    }

    pub(in crate::views::search) fn handle_viewport_open_rpc_response(
        val: Value,
        seq: u64,
        silent: bool,
        queue: &Arc<Mutex<VecDeque<AsyncUiUpdate>>>,
    ) {
        if val.get("cancelled").and_then(Value::as_bool).unwrap_or(false) {
            Self::push_async(queue, AsyncUiUpdate::QueryCancelled { seq });
            return;
        }
        let raw_err = extract_viewport_open_raw_error(&val);
        let status_str = val.get("status").and_then(Value::as_str).unwrap_or("");
        let busy = status_str.eq_ignore_ascii_case("busy")
            || val.get("busy").and_then(Value::as_bool).unwrap_or(false);
        let initializing = val
            .get("initializing")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || status_str.eq_ignore_ascii_case("starting")
            || raw_err
                .as_deref()
                .map(is_initializing_error_text)
                .unwrap_or(false);
        let friendly_err = if initializing || busy {
            None
        } else {
            raw_err.map(|e| friendly_backend_error(&e))
        };
        let session_id = parse_u64_field(&val, "sessionId");
        let session_mode = val
            .get("sessionMode")
            .and_then(Value::as_str)
            .unwrap_or("sorted_4b")
            .to_string();
        let elapsed_ms = parse_u64_field(&val, "elapsedMs");
        let total_indexed = parse_u64_field(&val, "totalIndexed")
            .max(parse_u64_field(&val, "totalIndexedFiles"))
            .max(parse_u64_field(&val, "totalFiles"));
        let pinned_hits: Vec<SearchHit> = val
            .get("pinnedResults")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
            .unwrap_or_default();
        let first_page: Vec<SearchHit> = val
            .get("results")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
            .unwrap_or_default();
        let total_matched = parse_u64_field(&val, "totalMatched") as usize;
        let effective_total = if total_matched == 0 && !first_page.is_empty() {
            first_page.len()
        } else {
            total_matched
        };

        Self::push_async(
            queue,
            AsyncUiUpdate::ViewportOpened {
                seq,
                session_id,
                session_mode,
                total_matched: effective_total,
                total_indexed,
                pinned_hits,
                first_page,
                elapsed_ms,
                initializing,
                busy,
                error: friendly_err,
                silent,
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::views::search) fn dispatch_progressive_slice(
        &mut self,
        seq: u64,
        backend_query: String,
        mode: &'static str,
        cursor: u64,
        plan_id: u64,
        remaining_limit: usize,
        cx: &mut Context<Self>,
    ) {
        let payload = self.build_query_payload(
            &backend_query,
            mode,
            remaining_limit.max(1) as u64,
            true,
            cursor,
            plan_id,
        );
        let q_slot = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.query", payload, move |val| {
            Self::handle_query_rpc_response(val, seq, true, false, &q_slot);
        });
    }

    pub(in crate::views::search) fn handle_query_rpc_response(
        val: Value,
        seq: u64,
        progressive_slice: bool,
        silent: bool,
        queue: &Arc<Mutex<VecDeque<AsyncUiUpdate>>>,
    ) {
        if val.get("cancelled").and_then(Value::as_bool).unwrap_or(false) {
            Self::push_async(queue, AsyncUiUpdate::QueryCancelled { seq });
            return;
        }
        let raw_err = extract_viewport_open_raw_error(&val);
        let status_str = val.get("status").and_then(Value::as_str).unwrap_or("");
        let busy = status_str.eq_ignore_ascii_case("busy")
            || val.get("busy").and_then(Value::as_bool).unwrap_or(false);
        let initializing = val
            .get("initializing")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || status_str.eq_ignore_ascii_case("starting")
            || raw_err
                .as_deref()
                .map(is_initializing_error_text)
                .unwrap_or(false);

        let friendly_err = if initializing || busy {
            None
        } else {
            raw_err.map(|e| friendly_backend_error(&e))
        };

        let elapsed_ms = parse_u64_field(&val, "elapsedMs");
        let total_indexed = parse_u64_field(&val, "totalIndexed")
            .max(parse_u64_field(&val, "totalIndexedFiles"))
            .max(parse_u64_field(&val, "totalFiles"));

        // 100% 信任后端分类前缀过滤结果，绝不做会静默丢弃 .wps/.ofd/.vue/.lua 等合法文件的前端二次过滤！
        let hits: Vec<SearchHit> = val
            .get("results")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_hit_from_json).collect())
            .unwrap_or_default();

        let has_more = val
            .get("hasMore")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let next_cursor = parse_u64_field(&val, "nextCursor");
        let plan_id = parse_u64_field(&val, "planId");
        let total_candidates = parse_u64_field(&val, "totalCandidates");

        Self::push_async(
            queue,
            AsyncUiUpdate::QueryResults {
                seq,
                hits,
                elapsed_ms,
                total_indexed,
                initializing,
                busy,
                error: friendly_err,
                has_more,
                next_cursor,
                plan_id,
                total_candidates,
                progressive_slice,
                silent,
            },
        );
    }

    pub(in crate::views::search) fn schedule_cold_start_retry(&mut self, retry_seq: u64, cx: &mut Context<Self>) {
        let max_dur = Duration::from_secs(COLD_START_RETRY_MAX_SECS);
        let started = match self.cold_start_retry.begin_or_continue(Instant::now(), max_dur) {
            ColdStartRetryDecision::Retry { started_at, .. } => started_at,
            ColdStartRetryDecision::TimedOut { .. } => {
                self.service_initializing = false;
                self.searching = false;
                self.error_banner =
                    Some(i18n::tr_zh_str("全盘索引服务首次建库耗时较长，请稍后重试"));
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(COLD_START_RETRY_INTERVAL_MS))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.query_seq != retry_seq {
                    return;
                }
                if started.elapsed() < max_dur {
                    view.trigger_search_internal(Some(started), false, cx);
                } else {
                    view.cold_start_retry.reset();
                    view.service_initializing = false;
                    view.searching = false;
                    view.error_banner =
                        Some(i18n::tr_zh_str("全盘索引服务首次建库耗时较长，请稍后重试"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ── 搜索历史自动沉淀与操作 ──────────────────────────────────────────────

    pub(in crate::views::search) fn schedule_auto_record_history(&mut self, cx: &mut Context<Self>) {
        let term = self.query.trim().to_string();
        if !is_recordable_search_query(&term) {
            return;
        }
        self.history_record_seq = self.history_record_seq.wrapping_add(1);
        let ticket = self.history_record_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SEARCH_HISTORY_AUTO_RECORD_DELAY_MS))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.history_record_seq == ticket && view.query.trim() == term {
                    view.record_search_history(&term, cx);
                }
            });
        })
        .detach();
    }

    pub(in crate::views::search) fn record_search_history(&mut self, raw_term: &str, cx: &mut Context<Self>) {
        let trimmed = raw_term.trim();
        if !is_recordable_search_query(trimmed) {
            return;
        }
        if self.last_recorded_query.eq_ignore_ascii_case(trimmed) {
            return;
        }
        self.last_recorded_query = trimmed.to_string();
        let lower = trimmed.to_lowercase();
        let prev_count = self
            .search_history
            .iter()
            .find(|h| h.search.to_lowercase() == lower)
            .map(|h| h.search_count)
            .unwrap_or(0);
        self.search_history
            .retain(|h| h.search.to_lowercase() != lower);
        self.search_history.insert(
            0,
            SearchHistoryItem {
                search: trimmed.to_string(),
                search_count: prev_count + 1,
                last_search_date: 0,
            },
        );
        self.search_history.truncate(SEARCH_HISTORY_MAX_ITEMS);

        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "search.recordSearch",
                json!({ "query": trimmed, "search": trimmed }),
            );
        }
        cx.notify();
    }

    pub(in crate::views::search) fn remove_history_item(&mut self, term: &str, cx: &mut Context<Self>) {
        let lower = term.trim().to_lowercase();
        self.search_history
            .retain(|h| h.search.trim().to_lowercase() != lower);
        if self.last_recorded_query.to_lowercase() == lower {
            self.last_recorded_query.clear();
        }
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "search.removeSearchHistory",
                json!({ "search": term, "query": term }),
            );
        }
        cx.notify();
    }

    pub(in crate::views::search) fn clear_all_history(&mut self, cx: &mut Context<Self>) {
        self.search_history.clear();
        self.last_recorded_query.clear();
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.clearSearchHistory", json!({}));
        }
        self.action_notice = Some(i18n::tr_zh_str("已清空最近搜索历史"));
        cx.notify();
    }

    // ── 固定常用搜索 (Pinned Searches) ───────────────────────────────────────

    pub(in crate::views::search) fn is_current_search_pinned(&self) -> bool {
        let q = self.query.trim();
        if q.is_empty() && self.folder_scope.is_none() {
            return false;
        }
        self.settings.pinned_searches.iter().any(|p| {
            p.query.eq_ignore_ascii_case(q)
                && p.folder_scope == self.folder_scope
                && p.category.as_deref().unwrap_or("all") == self.category
                && p.search_mode.as_deref().unwrap_or("name") == self.search_mode
        })
    }

    pub(in crate::views::search) fn toggle_pin_current_search(&mut self, cx: &mut Context<Self>) {
        let q = self.query.trim().to_string();
        if q.is_empty() && self.folder_scope.is_none() {
            self.action_notice = Some(i18n::tr_zh_str("请先输入关键词或限定目录后再固定搜索"));
            cx.notify();
            return;
        }
        if let Some(pos) = self.settings.pinned_searches.iter().position(|p| {
            p.query.eq_ignore_ascii_case(&q)
                && p.folder_scope == self.folder_scope
                && p.category.as_deref().unwrap_or("all") == self.category
                && p.search_mode.as_deref().unwrap_or("name") == self.search_mode
        }) {
            let removed = self.settings.pinned_searches.remove(pos);
            if self.settings.default_pinned_search_id == removed.id {
                self.settings.default_pinned_search_id.clear();
                self.save_settings_patch(json!({
                    "defaultPinnedSearchId": "",
                    "uiPreferences": { "defaultPinnedSearchId": "" }
                }));
            }
            self.persist_pinned_searches(cx);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已取消固定搜索：{{name}}",
                &[("name", removed.name.as_str())],
            ));
        } else {
            let label = if !q.is_empty() {
                q.clone()
            } else {
                self.folder_scope
                    .as_deref()
                    .map(folder_scope_display_label)
                    .unwrap_or_else(|| i18n::tr_zh_str("常用搜索"))
            };
            let id = format!(
                "pin-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            );
            self.settings.pinned_searches.insert(
                0,
                PinnedSearchItem {
                    id,
                    name: label.clone(),
                    query: q,
                    folder_scope: self.folder_scope.clone(),
                    category: if self.category == "all" {
                        None
                    } else {
                        Some(self.category.to_string())
                    },
                    search_mode: if self.search_mode == "name" {
                        None
                    } else {
                        Some(self.search_mode.to_string())
                    },
                },
            );
            self.settings.pinned_searches.truncate(24);
            self.persist_pinned_searches(cx);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已固定常用搜索：{{name}}",
                &[("name", label.as_str())],
            ));
        }
        cx.notify();
    }

    pub(in crate::views::search) fn apply_pinned_search(
        &mut self,
        item: &PinnedSearchItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_apply_default_scope_on_settings_sync = false;
        self.last_applied_launch_scope = None;
        self.folder_scope = item.folder_scope.clone();
        self.search_mode = canonical_backend_search_mode(
            item.search_mode.as_deref().unwrap_or("name"),
        );
        self.category = resolved_pinned_search_category(item);
        self.content_sub_scope = None;
        self.query = item.query.clone();
        let q_val = item.query.clone();
        self.query_input.update(cx, |st, cx| {
            st.set_value(q_val, window, cx);
            st.focus(window, cx);
        });
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
    }

}
