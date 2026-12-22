// ─────────────────────────────────────────────────────────────────────────────
// settings_media/capture_history.rs — 截图历史缩略图网格与多维筛选工作台 (history)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 截图历史条目元数据视图（统一解析 id / 尺寸 / 路径 / 来源应用 / 窗口标题 / 收藏态）
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HistoryEntryMeta {
    pub id: u64,
    pub index: i64,
    pub width: i64,
    pub height: i64,
    pub timestamp: String,
    pub file_path: String,
    pub source_app: String,
    pub window_title: String,
    pub starred: bool,
}

pub(super) fn parse_history_entry_meta(item: &Value, orig_pos: usize) -> HistoryEntryMeta {
    let id = item.get("id").and_then(Value::as_u64).unwrap_or(0);
    let index = item
        .get("index")
        .and_then(Value::as_i64)
        .unwrap_or(orig_pos as i64);
    let width = item.get("width").and_then(Value::as_i64).unwrap_or(0);
    let height = item.get("height").and_then(Value::as_i64).unwrap_or(0);
    let timestamp = item
        .get("timestamp")
        .or_else(|| item.get("createdAt"))
        .and_then(Value::as_str)
        .map(|s| s.replace('T', " "))
        .unwrap_or_default();
    let file_path = item
        .get("filePath")
        .or_else(|| item.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let source_app = item
        .get("sourceApp")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let window_title = item
        .get("windowTitle")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let starred = item
        .get("starred")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    HistoryEntryMeta {
        id,
        index,
        width,
        height,
        timestamp,
        file_path,
        source_app,
        window_title,
        starred,
    }
}

/// 统计截图历史中所有非空来源应用（忽略大小写去重并保留首个规范大小写，按频次降序/名称升序稳定排列）
pub(super) fn collect_history_source_apps(items: &[Value]) -> Vec<(String, usize)> {
    let mut buckets: HashMap<String, (String, usize)> = HashMap::new();
    for (pos, it) in items.iter().enumerate() {
        let meta = parse_history_entry_meta(it, pos);
        if meta.source_app.is_empty() {
            continue;
        }
        let key = meta.source_app.to_ascii_lowercase();
        buckets
            .entry(key)
            .and_modify(|e| e.1 += 1)
            .or_insert((meta.source_app, 1));
    }
    let mut list: Vec<(String, usize)> = buckets.into_values().collect();
    list.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()))
    });
    list
}

/// 截图历史多维复合过滤：支持仅看收藏 + 来源应用精确筛选 + 关键字模糊匹配（路径/时间/来源应用/窗口标题）
pub(super) fn filter_history_indices(
    items: &[Value],
    query: &str,
    starred_only: bool,
    source_app_filter: &str,
) -> Vec<usize> {
    let q = query.trim().to_ascii_lowercase();
    let app_q = source_app_filter.trim().to_ascii_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(pos, it)| {
            let meta = parse_history_entry_meta(it, *pos);
            if starred_only && !meta.starred {
                return false;
            }
            if !app_q.is_empty() && !meta.source_app.eq_ignore_ascii_case(&app_q) {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            meta.file_path.to_ascii_lowercase().contains(&q)
                || meta.timestamp.to_ascii_lowercase().contains(&q)
                || meta.source_app.to_ascii_lowercase().contains(&q)
                || meta.window_title.to_ascii_lowercase().contains(&q)
        })
        .map(|(pos, _)| pos)
        .collect()
}


pub(super) const HISTORY_THUMB_LRU_CAP: usize = 48;

#[derive(Default)]
pub(super) struct HistoryThumbLru {
    entries: HashMap<String, Arc<Image>>,
    order: VecDeque<String>,
}

impl HistoryThumbLru {
    fn get(&mut self, key: &str) -> Option<Arc<Image>> {
        let hit = self.entries.get(key)?.clone();
        self.order.retain(|k| k != key);
        self.order.push_back(key.to_string());
        Some(hit)
    }

    fn insert(&mut self, key: String, img: Arc<Image>) {
        if self.entries.contains_key(&key) {
            self.order.retain(|k| k != &key);
        } else {
            while self.entries.len() >= HISTORY_THUMB_LRU_CAP {
                let Some(evict) = self.order.pop_front() else {
                    break;
                };
                self.entries.remove(&evict);
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, img);
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.entries.shrink_to_fit();
        self.order.clear();
        self.order.shrink_to_fit();
    }
}

pub(super) fn history_thumbnail_cache() -> &'static Mutex<HistoryThumbLru> {
    static CACHE: OnceLock<Mutex<HistoryThumbLru>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HistoryThumbLru::default()))
}

/// 离开截图历史页或触发显式内存修剪时释放缩略图 LRU，防止历史 Base64 位图永久滞留堆内存
pub(in crate::views::settings_view) fn clear_history_thumbnail_cache() {
    if let Ok(mut guard) = history_thumbnail_cache().lock() {
        guard.clear();
    }
}

pub(super) fn decode_cached_thumbnail(cache_key: &str, raw_b64: &str) -> Option<Arc<Image>> {
    if raw_b64.trim().is_empty() {
        return None;
    }
    if let Ok(mut guard) = history_thumbnail_cache().lock() {
        if let Some(hit) = guard.get(cache_key) {
            return Some(hit);
        }
    }
    let (fmt, bytes) = decode_base64_image_bytes(raw_b64)?;
    let arc = Arc::new(Image::from_bytes(fmt, bytes));
    if let Ok(mut guard) = history_thumbnail_cache().lock() {
        guard.insert(cache_key.to_string(), arc.clone());
    }
    Some(arc)
}


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 截图历史工作台 (history) — 真实缩略图网格 + QuickLook 直呼大图 + 因果提示 + 完整动作
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_history_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 按需补充拉取 capture 与 hotkeys 域，确保冷启直达历史页也能实时读取自动保存状态与真实截图热键
        if is_ipc_connected() {
            if !self.domains.contains_key("capture")
                && !self.ui_flags.get("hist_fetched_cap").copied().unwrap_or(false)
            {
                self.ui_flags.insert("hist_fetched_cap".into(), true);
                self.fetch_rpc_into("capture", "capture.getSettings", json!({}), cx);
            }
            if !self.domains.contains_key("hotkeys")
                && !self.ui_flags.get("hist_fetched_hk").copied().unwrap_or(false)
            {
                self.ui_flags.insert("hist_fetched_hk".into(), true);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
        }

        let shot_hotkey_label = self
            .domains
            .get("hotkeys")
            .and_then(|h| h.get("Screenshot"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let shot_trigger_phrase = match &shot_hotkey_label {
            Some(hk) => i18n::tr_zh_fmt_str("按下 {{hk}} ", &[("hk", &format!("{}", hk))]),
            None => i18n::tr_zh_str("按下截图快捷键"),
        };
        let cap_dom = self.domains.get("capture");
        let auto_copy_disabled = cap_dom
            .and_then(|c| c.get("copyToClipboard"))
            .and_then(Value::as_bool)
            == Some(false);
        let auto_save_disabled = cap_dom
            .and_then(|c| c.get("saveToFile"))
            .and_then(Value::as_bool)
            == Some(false);
        let both_outputs_disabled = auto_copy_disabled && auto_save_disabled;
        let persist_history_disabled = cap_dom
            .and_then(|c| c.get("persistHistory"))
            .and_then(Value::as_bool)
            == Some(false);

        let total_cnt = self.history_items.len();
        let starred_cnt = self
            .history_items
            .iter()
            .filter(|it| it.get("starred").and_then(Value::as_bool).unwrap_or(false))
            .count();
        let source_apps = collect_history_source_apps(&self.history_items);
        let effective_app_filter = if !self.history_app_filter.is_empty()
            && source_apps
                .iter()
                .any(|(app, _)| app.eq_ignore_ascii_case(&self.history_app_filter))
        {
            self.history_app_filter.clone()
        } else {
            String::new()
        };
        let has_active_filter = !self.history_filter.trim().is_empty()
            || self.history_starred_only
            || !effective_app_filter.is_empty();

        let filtered: Vec<(usize, Value)> = filter_history_indices(
            &self.history_items,
            &self.history_filter,
            self.history_starred_only,
            &effective_app_filter,
        )
        .into_iter()
        .filter_map(|pos| self.history_items.get(pos).cloned().map(|v| (pos, v)))
        .collect();

        let cols: usize = if is_narrow { 2 } else { 3 };
        let total_cnt_s = total_cnt.to_string();
        let starred_cnt_s = starred_cnt.to_string();
        let tab_all_lbl = fmt_bilingual(
            "全部 ({{count}})",
            "All ({{count}})",
            &[("count", total_cnt_s.as_str())],
        );
        let tab_starred_lbl = fmt_bilingual(
            "仅收藏 ({{count}})",
            "Starred ({{count}})",
            &[("count", starred_cnt_s.as_str())],
        );

        v_flex()
            .gap(px(12.0))
            // 顶部高级筛选工具栏：搜索 + 全部/仅收藏分段切换 + 刷新/清空
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(210.0))
                            .child(
                                crate::ui_primitives::t3k_input(
                                    self.lazy_input(super::LazyInputSlot::HistorySearch),
                                    BTN_H_STANDARD,
                                )
                                .cleanable(true),
                            ),
                    )
                    .child(
                        segmented_track(pal)
                            .flex_shrink_0()
                            .child(
                                segmented_item(
                                    "hist-seg-all",
                                    tab_all_lbl,
                                    !self.history_starred_only,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.history_starred_only {
                                        this.history_starred_only = false;
                                        cx.notify();
                                    }
                                })),
                            )
                            .child(
                                segmented_item(
                                    "hist-seg-starred",
                                    tab_starred_lbl,
                                    self.history_starred_only,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.history_starred_only {
                                        this.history_starred_only = true;
                                        cx.notify();
                                    }
                                })),
                            ),
                    )
                    .child(
                        std_button("hist-refresh", i18n::tr_zh_str("刷新历史"), BTN_H_STANDARD)
                            .outline()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fetch_domain_for_page("history", cx);
                            })),
                    )
                    .child(
                        std_button("hist-clear", i18n::tr_zh_str("清空全部历史"), BTN_H_STANDARD)
                            .danger()
                            .flex_shrink_0()
                            .disabled(total_cnt == 0)
                            .icon(t3k_btn_icon("trash-2"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_confirm_modal(
                                    i18n::tr_zh_str("确认清空全部截图历史？"),
                                    i18n::tr_zh_str("将移除全部内存暂存与截图历史列表索引（已保存到本地文件夹的原图文件不会被删除）。此操作不可撤销。"),
                                    i18n::tr_zh_str("确认清空"),
                                    true,
                                    "history.clear",
                                    json!({}),
                                    i18n::tr_zh_str("已清空全部截图历史记录"),
                                    "history",
                                    cx,
                                );
                            })),
                    ),
            )
            // 来源应用动态过滤芯片条（仅当历史中存在至少 1 条非空 sourceApp 时显现）
            .when(!source_apps.is_empty(), |col| {
                let all_apps_active = effective_app_filter.is_empty();
                col.child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .gap(px(6.0))
                        .flex_wrap()
                        .items_center()
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(4.5))
                                .items_center()
                                .child(lucide_svg("app-window", 12.5).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or("", "来源应用", "Source App")),
                                ),
                        )
                        .child(
                            selectable_chip(
                                "hist-app-all",
                                i18n::t_or_str("", "全部应用", "All Apps"),
                                all_apps_active,
                                pal,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.history_app_filter.is_empty() {
                                    this.history_app_filter.clear();
                                    cx.notify();
                                }
                            })),
                        )
                        .children(source_apps.iter().enumerate().map(|(ai, (app_name, cnt))| {
                            let active = !all_apps_active
                                && effective_app_filter.eq_ignore_ascii_case(app_name);
                            let app_target = app_name.clone();
                            let chip_lbl = format!("{app_name} ({cnt})");
                            h_dir()
                                .id(SharedString::from(format!("hist-app-{ai}")))
                                .h(crate::typography::spx(BTN_H_COMPACT))
                                .max_w_full()
                                .overflow_hidden()
                                .px(px(9.0))
                                .rounded(px(R_CONTROL))
                                .gap(px(5.5))
                                .items_center()
                                .cursor_pointer()
                                .bg(if active {
                                    pal.surface_bg
                                } else {
                                    pal.control_track
                                })
                                .border_1()
                                .border_color(if active {
                                    pal.accent_border
                                } else {
                                    pal.border_hairline
                                })
                                .when(!active, |el| {
                                    el.hover(move |s| {
                                        s.bg(pal.surface_elevated)
                                            .border_color(pal.border_subtle)
                                            .text_color(pal.text_primary)
                                    })
                                })
                                .child(app_icon_badge(
                                    get_cached_process_icon(app_name),
                                    "app-window",
                                    14.0,
                                    if active { pal.accent_text } else { pal.text_muted },
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if active {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        })
                                        .child(chip_lbl),
                                )
                                .when(active, |el| {
                                    el.child(
                                        lucide_svg("check", 11.5)
                                            .flex_shrink_0()
                                            .text_color(pal.accent_text),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.history_app_filter.eq_ignore_ascii_case(&app_target) {
                                        this.history_app_filter.clear();
                                    } else {
                                        this.history_app_filter = app_target.clone();
                                    }
                                    cx.notify();
                                }))
                        })),
                )
            })
            // 方案 B2 因果引导卡：
            // 1) 当「自动复制」与「自动保存」均关闭且历史为空时：说明常规确认截图不会记入历史，提供一键开启；
            // 2) 当至少开启一项输出但关闭了「重启后保留截图历史」时：说明当前为纯内存暂存模式（退出不留磁盘缓存），提供一键开启持久化。
            .when(total_cnt == 0 && both_outputs_disabled, |col| {
                col.child(
                    notice_banner(
                        "circle-alert",
                        pal.warning,
                        i18n::tr_zh_str("自动复制与自动保存均已关闭"),
                        i18n::tr_zh_str("常规确认截图当前不会记入历史（显式按 Ctrl+C 复制或另存为仍会记录）。开启任一输出开关后即可自动汇总到此历史库。"),
                        pal,
                    )
                    .items_center()
                    .child(
                        std_button(
                            "hist-enable-autosave",
                            i18n::tr_zh_str("开启自动复制"),
                            BTN_H_COMPACT,
                        )
                        .primary()
                        .flex_shrink_0()
                        .icon(t3k_btn_icon("check"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let dom = this
                                .domains
                                .entry("capture".to_string())
                                .or_insert_with(|| json!({}));
                            write_dotted_value(dom, "copyToClipboard", json!(true));
                            this.invoke_host_action_and_refresh(
                                "capture.updateSettings",
                                json!({ "copyToClipboard": true }),
                                i18n::tr_zh_str("已开启「截图完成自动复制到剪贴板」"),
                                "history",
                                cx,
                            );
                            if is_ipc_connected() {
                                this.fetch_rpc_into(
                                    "capture",
                                    "capture.getSettings",
                                    json!({}),
                                    cx,
                                );
                            }
                        })),
                    ),
                )
            })
            .when(!both_outputs_disabled && persist_history_disabled, |col| {
                col.child(
                    notice_banner(
                        "info",
                        pal.accent,
                        i18n::tr_zh_str("当前仅在本次会话内存中保留历史"),
                        i18n::tr_zh_str("「重启后保留截图历史」已关闭，退出软件后不保留任何内部磁盘缓存。如需重启找回并一键重新贴图，可随时开启。"),
                        pal,
                    )
                    .items_center()
                    .child(
                        std_button(
                            "hist-enable-persist",
                            i18n::tr_zh_str("开启重启保留"),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .flex_shrink_0()
                        .icon(t3k_btn_icon("check"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let dom = this
                                .domains
                                .entry("capture".to_string())
                                .or_insert_with(|| json!({}));
                            write_dotted_value(dom, "persistHistory", json!(true));
                            this.invoke_host_action_and_refresh(
                                "capture.updateSettings",
                                json!({ "persistHistory": true }),
                                i18n::tr_zh_str("已开启「重启后保留截图历史」"),
                                "history",
                                cx,
                            );
                            if is_ipc_connected() {
                                this.fetch_rpc_into(
                                    "capture",
                                    "capture.getSettings",
                                    json!({}),
                                    cx,
                                );
                            }
                        })),
                    ),
                )
            })
            // 缩略图网格主体
            .child(if filtered.is_empty() {
                elevated_card(pal)
                    .p(px(30.0))
                    .items_center()
                    .gap(px(8.0))
                    .child(lucide_svg("history", 24.0).text_color(pal.text_muted))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if total_cnt == 0 {
                                i18n::tr_zh_str("暂无截图历史记录")
                            } else {
                                i18n::tr_zh_str("没有匹配当前筛选条件的截图")
                            }),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_fmt_str("{{shot_trigger_phrase}}完成区域截图后将自动出现在此处，支持单击 QuickLook 大图预览、原坐标一键贴图、复制、另存与定位文件夹", &[("shot_trigger_phrase", &format!("{}", shot_trigger_phrase))])),
                    )
                    .when(total_cnt == 0, |c| {
                        c.child(
                            std_button("hist-try-cap", i18n::tr_zh_str("立即截图一次"), BTN_H_STANDARD)
                                .primary()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("camera"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "capture.triggerScreenshot",
                                        json!({}),
                                        i18n::tr_zh_str("已拉起区域截图"),
                                        cx,
                                    );
                                })),
                        )
                    })
                    .when(total_cnt > 0 && has_active_filter, |c| {
                        c.child(
                            std_button(
                                "hist-reset-filters",
                                i18n::t_or("", "重置筛选条件", "Reset Filters"),
                                BTN_H_COMPACT,
                            )
                            .outline()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.history_filter.clear();
                                this.history_starred_only = false;
                                this.history_app_filter.clear();
                                let search_inp =
                                    this.lazy_input(super::LazyInputSlot::HistorySearch).clone();
                                search_inp.update(cx, |s, cx| s.set_value("", window, cx));
                                cx.notify();
                            })),
                        )
                    })
                    .into_any_element()
            } else {
                v_flex()
                    .gap(px(12.0))
                    .children(filtered.chunks(cols).enumerate().map(|(row_i, row_slice)| {
                        let pad_count = cols.saturating_sub(row_slice.len());
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(12.0))
                            .items_stretch()
                            .children(row_slice.iter().enumerate().map(|(col_i, (orig_pos, item))| {
                                let card_idx = row_i * cols + col_i;
                                let orig_pos_val = *orig_pos;
                                let meta = parse_history_entry_meta(item, orig_pos_val);
                                let id = meta.id;
                                let orig_idx = meta.index;
                                let w = meta.width;
                                let h = meta.height;
                                let ts = if meta.timestamp.is_empty() {
                                    i18n::tr_zh_str("近期截图")
                                } else {
                                    meta.timestamp.clone()
                                };
                                let fpath = meta.file_path.clone();
                                let source_app = meta.source_app.clone();
                                let window_title = meta.window_title.clone();
                                let is_starred = meta.starred;
                                let has_file_path = !fpath.is_empty();
                                let fname = if !has_file_path {
                                    i18n::tr_zh_str("内存暂存")
                                } else {
                                    file_basename(&fpath)
                                };

                                // 兼容解析 base64 / thumbnail / thumbnailBase64 / thumbnailDataUrl
                                let raw_b64 = item
                                    .get("base64")
                                    .or_else(|| item.get("thumbnail"))
                                    .or_else(|| item.get("thumbnailBase64"))
                                    .or_else(|| item.get("thumbnailDataUrl"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                let cache_key = if id > 0 {
                                    format!("id:{id}:{}", raw_b64.len())
                                } else {
                                    let head = &raw_b64[..raw_b64.len().min(24)];
                                    format!("idx:{orig_idx}:{}:{head}", raw_b64.len())
                                };
                                let decoded_thumb = decode_cached_thumbnail(&cache_key, raw_b64);
                                let disk_fallback: Option<PathBuf> =
                                    if decoded_thumb.is_none() && has_file_path {
                                        let p = Path::new(&fpath);
                                        if p.is_file() {
                                            Some(p.to_path_buf())
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    };

                                let has_open_key = id > 0 || orig_idx >= 0;
                                let open_payload = if id > 0 {
                                    json!({ "id": id, "index": orig_idx })
                                } else {
                                    json!({ "index": orig_idx })
                                };
                                let copy_save_payload = if id > 0 {
                                    json!({ "id": id, "index": orig_idx, "path": fpath })
                                } else {
                                    json!({ "index": orig_idx, "path": fpath })
                                };
                                let edit_markup_payload = if id > 0 {
                                    json!({ "id": id })
                                } else {
                                    json!({ "id": 0, "index": orig_idx })
                                };

                                let p_open_thumb = open_payload.clone();
                                let p_open_btn = open_payload.clone();
                                let p_copy = copy_save_payload.clone();
                                let p_save = copy_save_payload.clone();
                                let p_del = open_payload;
                                let fpath_ql = fpath.clone();
                                let fpath_pin_fb2 = fpath.clone();
                                let fpath_folder = fpath.clone();
                                let fpath_display = fpath.clone();
                                let thumb_tip: SharedString = if has_file_path {
                                    i18n::tr_zh("单击 QuickLook 大图预览")
                                } else {
                                    i18n::tr_zh("内存暂存截图：单击恢复原坐标桌面贴图")
                                };
                                let star_tip: SharedString = if is_starred {
                                    i18n::t_or(
                                        "",
                                        "已收藏 · 免自动清理（点击取消收藏）",
                                        "Starred · Exempt from auto-pruning (click to unstar)",
                                    )
                                } else {
                                    i18n::t_or(
                                        "",
                                        "星标收藏（免自动清理）",
                                        "Star to keep (exempt from auto-pruning)",
                                    )
                                };
                                let star_amber = Hsla::from(rgb(0xF59E0B));
                                let star_text_col = if pal.dark {
                                    Hsla::from(rgb(0xFBBF24))
                                } else {
                                    Hsla::from(rgb(0xB45309))
                                };
                                let star_bg = if is_starred {
                                    if pal.dark {
                                        hex_alpha(0xF59E0B, 0x30)
                                    } else {
                                        hex_alpha(0xFEF3C7, 0xF4)
                                    }
                                } else {
                                    pal.surface_bg
                                };
                                let star_bd = if is_starred {
                                    hex_alpha(0xF59E0B, if pal.dark { 0x82 } else { 0x99 })
                                } else {
                                    pal.border_subtle
                                };
                                let has_context_meta =
                                    !source_app.is_empty() || !window_title.is_empty();

                                elevated_card(pal)
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .when(is_starred, |card| {
                                        card.border_color(hex_alpha(
                                            0xF59E0B,
                                            if pal.dark { 0x62 } else { 0x70 },
                                        ))
                                    })
                                    // 顶部真实缩略图画布（单击直呼原生 GPUI QuickLook 大图预览，纯内存条目回退原坐标贴图）
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("h-thumb-{card_idx}")))
                                            .relative()
                                            .w_full()
                                            .h(px(136.0))
                                            .bg(pal.surface_elevated)
                                            .border_b_1()
                                            .border_color(pal.divider)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .overflow_hidden()
                                            .cursor_pointer()
                                            .tooltip(move |w, cx| {
                                                Tooltip::new(thumb_tip.clone()).build(w, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !fpath_ql.is_empty() {
                                                    push_host_command(
                                                        HostUiCommand::ShowQuickLook {
                                                            path: fpath_ql.clone(),
                                                            preview_only: false,
                                                        },
                                                    );
                                                } else if has_open_key {
                                                    this.invoke_host_action(
                                                        "history.open",
                                                        p_open_thumb.clone(),
                                                        i18n::tr_zh_str("已在原坐标恢复桌面贴图"),
                                                        cx,
                                                    );
                                                }
                                            }))
                                            .child(if let Some(img_arc) = decoded_thumb {
                                                img(img_arc)
                                                    .w_full()
                                                    .h(px(136.0))
                                                    .object_fit(ObjectFit::Contain)
                                                    .into_any_element()
                                            } else if let Some(path_buf) = disk_fallback {
                                                img(path_buf)
                                                    .w_full()
                                                    .h(px(136.0))
                                                    .object_fit(ObjectFit::Contain)
                                                    .into_any_element()
                                            } else {
                                                v_flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .child(
                                                        lucide_svg("image", 24.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(if has_file_path {
                                                                i18n::tr_zh_str("单击 QuickLook 预览")
                                                            } else {
                                                                i18n::tr_zh_str("单击恢复贴图")
                                                            }),
                                                    )
                                                    .into_any_element()
                                            })
                                            // 顶部双向悬浮叠层：起始端星标收藏胶囊 + 末端分辨率胶囊（自动适配 RTL 且互不遮挡）
                                            .child(
                                                h_dir()
                                                    .absolute()
                                                    .top(px(7.0))
                                                    .left(px(7.0))
                                                    .right(px(7.0))
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .child(
                                                        h_dir()
                                                            .id(SharedString::from(format!(
                                                                "h-star-{card_idx}"
                                                            )))
                                                            .h(px(23.0))
                                                            .px(px(if is_starred { 7.5 } else { 6.5 }))
                                                            .rounded(px(99.0))
                                                            .bg(star_bg)
                                                            .border_1()
                                                            .border_color(star_bd)
                                                            .gap(px(4.0))
                                                            .items_center()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .hover(move |s| {
                                                                s.border_color(star_amber)
                                                                    .bg(if pal.dark {
                                                                        hex_alpha(0xF59E0B, 0x38)
                                                                    } else {
                                                                        hex_alpha(0xFEF3C7, 0xFA)
                                                                    })
                                                            })
                                                            .tooltip(move |w, cx| {
                                                                Tooltip::new(star_tip.clone())
                                                                    .build(w, cx)
                                                            })
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                |_, _, cx| {
                                                                    cx.stop_propagation();
                                                                },
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let next_starred = !is_starred;
                                                                    // 1. 乐观更新本地列表，确保点击瞬间零延迟切换星标态
                                                                    let target_slot = if id > 0 {
                                                                        this.history_items
                                                                            .iter_mut()
                                                                            .find(|entry| {
                                                                                entry
                                                                                    .get("id")
                                                                                    .and_then(
                                                                                        Value::as_u64,
                                                                                    )
                                                                                    == Some(id)
                                                                            })
                                                                    } else {
                                                                        this.history_items
                                                                            .get_mut(orig_pos_val)
                                                                    };
                                                                    if let Some(Value::Object(obj)) =
                                                                        target_slot
                                                                    {
                                                                        obj.insert(
                                                                            "starred".to_string(),
                                                                            json!(next_starred),
                                                                        );
                                                                    }
                                                                    cx.notify();

                                                                    // 2. 异步持久化至 C++ 后端，失败则精确回滚
                                                                    if id > 0 {
                                                                        this.call_rpc_media_cb(
                                                                            "history.setStarred",
                                                                            json!({
                                                                                "id": id,
                                                                                "starred": next_starred
                                                                            }),
                                                                            6_000,
                                                                            window,
                                                                            cx,
                                                                            move |view, resp, _, _| {
                                                                                let ok = resp
                                                                                    .get("success")
                                                                                    .and_then(
                                                                                        Value::as_bool,
                                                                                    )
                                                                                    .unwrap_or(true);
                                                                                if !ok {
                                                                                    if let Some(
                                                                                        Value::Object(
                                                                                            obj,
                                                                                        ),
                                                                                    ) = view
                                                                                        .history_items
                                                                                        .iter_mut()
                                                                                        .find(|e| {
                                                                                            e.get("id")
                                                                                                .and_then(Value::as_u64)
                                                                                                == Some(id)
                                                                                        })
                                                                                    {
                                                                                        obj.insert(
                                                                                            "starred".to_string(),
                                                                                            json!(!next_starred),
                                                                                        );
                                                                                    }
                                                                                    let err = resp
                                                                                        .get("error")
                                                                                        .and_then(
                                                                                            Value::as_str,
                                                                                        )
                                                                                        .map(friendly_backend_error)
                                                                                        .unwrap_or_else(|| {
                                                                                            i18n::t_or_str(
                                                                                                "",
                                                                                                "更新星标收藏状态失败",
                                                                                                "Failed to update starred state",
                                                                                            )
                                                                                        });
                                                                                    view.toast_text =
                                                                                        Some((err, true));
                                                                                } else {
                                                                                    view.toast_text = Some((
                                                                                        if next_starred {
                                                                                            i18n::t_or_str(
                                                                                                "",
                                                                                                "已星标收藏（免自动清理）",
                                                                                                "Starred (exempt from auto-pruning)",
                                                                                            )
                                                                                        } else {
                                                                                            i18n::t_or_str(
                                                                                                "",
                                                                                                "已取消星标收藏",
                                                                                                "Removed from starred",
                                                                                            )
                                                                                        },
                                                                                        false,
                                                                                    ));
                                                                                }
                                                                            },
                                                                        );
                                                                    }
                                                                },
                                                            ))
                                                            .child(
                                                                lucide_svg("star", 12.5).text_color(
                                                                    if is_starred {
                                                                        star_amber
                                                                    } else {
                                                                        pal.text_muted
                                                                    },
                                                                ),
                                                            )
                                                            .when(is_starred, |badge| {
                                                                badge.child(
                                                                    div()
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(star_text_col)
                                                                        .child(i18n::t_or(
                                                                            "",
                                                                            "已收藏",
                                                                            "Starred",
                                                                        )),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .px(px(7.0))
                                                            .py(px(2.0))
                                                            .rounded(px(99.0))
                                                            .bg(pal.surface_bg)
                                                            .border_1()
                                                            .border_color(pal.border_subtle)
                                                            .gap(px(4.0))
                                                            .items_center()
                                                            .child(
                                                                lucide_svg(
                                                                    if has_file_path { "eye" } else { "pin" },
                                                                    11.0,
                                                                )
                                                                .text_color(pal.accent_text),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .tabular_nums()
                                                                    .text_color(pal.text_primary)
                                                                    .child(format!("{w}×{h}")),
                                                            ),
                                                    ),
                                            ),
                                    )
                                    // 下半部元数据（含来源应用、完整窗口标题 Tooltip、文件路径）与 6 项快捷操作
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .p(px(10.0))
                                            .gap(px(6.0))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "h-ts-{card_idx}"
                                                            )),
                                                            ts,
                                                            crate::typography::TYPE_CAPTION,
                                                            FontWeight::MEDIUM,
                                                            pal.text_secondary,
                                                        )
                                                        .flex_1(),
                                                    )
                                                    .child(
                                                        div()
                                                            .max_w(px(124.0))
                                                            .min_w_0()
                                                            .px(px(6.0))
                                                            .py(px(1.0))
                                                            .rounded(px(R_CHIP))
                                                            .bg(pal.control_track)
                                                            .child(truncated_text_with_tooltip(
                                                                SharedString::from(format!(
                                                                    "h-fn-{card_idx}"
                                                                )),
                                                                fname,
                                                                crate::typography::TYPE_CAPTION,
                                                                FontWeight::MEDIUM,
                                                                pal.text_muted,
                                                            )),
                                                    ),
                                            )
                                            // 来源应用微晶徽章 + 窗口标题（悬浮完整展示）
                                            .when(has_context_meta, |meta_col| {
                                                meta_col.child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .gap(px(5.5))
                                                        .items_center()
                                                        .when(!source_app.is_empty(), |r| {
                                                            r.child(
                                                                h_dir()
                                                                    .max_w(px(136.0))
                                                                    .min_w_0()
                                                                    .flex_shrink_0()
                                                                    .px(px(6.0))
                                                                    .py(px(1.5))
                                                                    .rounded(px(R_CHIP))
                                                                    .bg(pal.control_track)
                                                                    .border_1()
                                                                    .border_color(pal.border_hairline)
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("app-window", 11.0)
                                                                            .text_color(pal.accent_text),
                                                                    )
                                                                    .child(
                                                                        truncated_text_with_tooltip(
                                                                            SharedString::from(format!(
                                                                                "h-app-{card_idx}"
                                                                            )),
                                                                            source_app.clone(),
                                                                            crate::typography::TYPE_CAPTION,
                                                                            FontWeight::SEMIBOLD,
                                                                            pal.text_primary,
                                                                        )
                                                                        .flex_1(),
                                                                    ),
                                                            )
                                                        })
                                                        .when(!window_title.is_empty(), |r| {
                                                            r.child(
                                                                truncated_text_with_tooltip(
                                                                    SharedString::from(format!(
                                                                        "h-wtitle-{card_idx}"
                                                                    )),
                                                                    window_title.clone(),
                                                                    crate::typography::TYPE_CAPTION,
                                                                    FontWeight::MEDIUM,
                                                                    pal.text_secondary,
                                                                )
                                                                .flex_1(),
                                                            )
                                                        }),
                                                )
                                            })
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(5.0))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("folder", 11.5)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "h-fpath-{card_idx}"
                                                            )),
                                                            if has_file_path {
                                                                fpath_display
                                                            } else {
                                                                i18n::tr_zh_str("仅内存暂存（尚未自动落盘）")
                                                            },
                                                            crate::typography::TYPE_CAPTION,
                                                            FontWeight::MEDIUM,
                                                            pal.text_muted,
                                                        )
                                                        .flex_1(),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .flex_wrap()
                                                    .gap(px(4.0))
                                                    .child(
                                                        h_dir()
                                                            .flex_shrink_0()
                                                            .gap(px(4.0))
                                                            .items_center()
                                                            .child(
                                                                std_button(
                                                                    SharedString::from(format!(
                                                                        "h-pin-{card_idx}"
                                                                    )),
                                                                    i18n::tr_zh_str("贴图"),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("pin"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        if has_open_key {
                                                                            this.invoke_host_action(
                                                                                "history.open",
                                                                                p_open_btn.clone(),
                                                                                i18n::tr_zh_str("已在原坐标恢复桌面贴图"),
                                                                                cx,
                                                                            );
                                                                        } else if !fpath_pin_fb2.is_empty()
                                                                        {
                                                                            this.invoke_host_action(
                                                                                "capture.pinImageFile",
                                                                                json!({ "path": fpath_pin_fb2 }),
                                                                                i18n::tr_zh_str("已将历史截图贴到屏幕"),
                                                                                cx,
                                                                            );
                                                                        }
                                                                    },
                                                                )),
                                                            )
                                                            .child(
                                                                std_button(
                                                                    SharedString::from(format!(
                                                                        "h-edit-{card_idx}"
                                                                    )),
                                                                    i18n::t_or("", "再次标注", "Annotate"),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("pencil"))
                                                                .tooltip(i18n::t_or(
                                                                    "",
                                                                    "一键打开该历史截图进入标注编辑器",
                                                                    "Reopen this screenshot in the annotation editor",
                                                                ))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.invoke_host_action(
                                                                            "history.editMarkup",
                                                                            edit_markup_payload.clone(),
                                                                            i18n::t_or_str(
                                                                                "",
                                                                                "已拉起该历史截图进入标注编辑",
                                                                                "Opened screenshot in annotation editor",
                                                                            ),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            ),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .flex_shrink_0()
                                                            .gap(px(3.0))
                                                            .items_center()
                                                            .child(
                                                                icon_button(
                                                                    SharedString::from(format!(
                                                                        "h-cp-{card_idx}"
                                                                    )),
                                                                    "copy",
                                                                    i18n::tr_zh_str("复制图片到剪贴板"),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.invoke_host_action(
                                                                            "capture.copyHistoryItem",
                                                                            p_copy.clone(),
                                                                            i18n::tr_zh_str("已将历史截图复制到剪贴板"),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                            .child(
                                                                icon_button(
                                                                    SharedString::from(format!(
                                                                        "h-sv-{card_idx}"
                                                                    )),
                                                                    "download",
                                                                    i18n::tr_zh_str("另存为图片文件..."),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.invoke_host_action(
                                                                            "capture.saveHistoryItemAs",
                                                                            p_save.clone(),
                                                                            i18n::tr_zh_str("已保存历史截图图片"),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                            .when(!fpath_folder.is_empty(), |r| {
                                                                r.child(
                                                                    icon_button(
                                                                        SharedString::from(format!(
                                                                            "h-dir-{card_idx}"
                                                                        )),
                                                                        "folder-open",
                                                                        i18n::tr_zh_str("打开文件所在目录"),
                                                                        BTN_H_COMPACT,
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.invoke_host_action(
                                                                                "system.openFolder",
                                                                                json!({ "path": fpath_folder }),
                                                                                i18n::tr_zh_str("已在文件管理器中定位截图"),
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                            })
                                                            .child(
                                                                media_flat_trash_button(
                                                                    SharedString::from(format!(
                                                                        "h-del-{card_idx}"
                                                                    )),
                                                                    i18n::tr_zh_str("删除此条历史"),
                                                                    pal,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.invoke_host_action_and_refresh(
                                                                            "history.remove",
                                                                            p_del.clone(),
                                                                            i18n::tr_zh_str("已删除该条截图历史"),
                                                                            "history",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            ),
                                                    ),
                                            ),
                                    )
                            }))
                            .children((0..pad_count).map(|_| div().flex_1().min_w_0()))
                    }))
                    .into_any_element()
            })
    }

}
