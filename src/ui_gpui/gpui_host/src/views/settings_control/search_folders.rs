// ─────────────────────────────────────────────────────────────────────────────
// settings_control/search_folders.rs — 网络路径 (UNC / NAS) 与自定义目录索引子模块 (Issue #363)
//
// 职责：
//   1. 提供 UNC / 映射网络盘 / 自定义目录路径归一化、卷键推导、展示名、千分位计数与校准周期格式化；
//   2. 维护本地浏览目录异步回包队列与 drain 消费落盘；
//   3. 渲染「网络路径 (UNC / NAS) 与自定义目录索引」卡片 UI。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::input::InputState;
use gpui_kit::Entity;

use super::*;
use crate::ui_primitives::collapsible_section_card;
use tools3000_settings_model::SettingsViewMode;

pub(super) const MAX_INDEXED_FOLDERS: usize = 64;

static FOLDER_INDEX_BROWSE_QUEUE: OnceLock<Mutex<Vec<Value>>> = OnceLock::new();

fn push_folder_index_browse_result(v: Value, dirty: &crate::views::settings_view::AsyncWakeFlag) {
    if let Ok(mut q) = FOLDER_INDEX_BROWSE_QUEUE
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
    {
        q.push(v);
    }
    dirty.store(true, Ordering::Release);
}

pub(super) fn normalize_indexed_folder_path(raw: &str) -> Option<String> {
    let mut s = raw.trim().trim_matches('"').trim();
    if s.is_empty() {
        return None;
    }
    // 处理 \\?\UNC\server\share（第 8 字节落在多字节字符中间时 `get` 返回 `None`，不会 panic）
    let is_unc = if s
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case(r"\\?\UNC\") || p.eq_ignore_ascii_case(r"\\.\UNC\"))
    {
        s = &s[8..];
        true
    } else if s.starts_with(r"\\") || s.starts_with("//") {
        let rest = &s[2..];
        if rest.is_empty()
            || rest.starts_with('?')
            || rest.starts_with('.')
            || rest.starts_with('\\')
            || rest.starts_with('/')
        {
            false
        } else {
            s = rest;
            true
        }
    } else {
        false
    };

    if is_unc {
        let mut parts: Vec<&str> = Vec::new();
        for seg in s.split(['\\', '/']) {
            if seg.is_empty() {
                continue;
            }
            if seg == "." || seg == ".." {
                return None;
            }
            parts.push(seg);
        }
        if parts.len() < 2 {
            return None;
        }
        return Some(format!(r"\\{}", parts.join(r"\")));
    }

    if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
        if s.as_bytes()[4..]
            .get(..7)
            .is_some_and(|h| h.eq_ignore_ascii_case(b"Volume{"))
        {
            return None;
        }
        s = &s[4..];
    }
    let sb = s.as_bytes();
    if sb.len() < 2 || !sb[0].is_ascii_alphabetic() || sb[1] != b':' {
        return None;
    }
    if sb.len() > 2 && !matches!(sb[2], b'\\' | b'/') {
        return None;
    }
    let drv = (sb[0] as char).to_ascii_uppercase();
    let mut segs: Vec<&str> = Vec::new();
    for seg in s[2..].split(['\\', '/']) {
        if seg.is_empty() {
            continue;
        }
        if seg == "." || seg == ".." {
            return None;
        }
        segs.push(seg);
    }
    if segs.is_empty() {
        Some(format!("{drv}:\\"))
    } else {
        Some(format!("{drv}:\\{}", segs.join(r"\")))
    }
}

pub(super) fn folder_volume_key(display_path: &str) -> String {
    let b = display_path.as_bytes();
    if b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
        format!("ext:{}:", (b[0] as char).to_ascii_lowercase())
    } else {
        format!("ext:{}", display_path.trim_end_matches('\\').to_lowercase())
    }
}

pub(super) fn derive_folder_label(display_path: &str, remote_unc: &str) -> String {
    let b = display_path.as_bytes();
    if b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
        if !remote_unc.trim().is_empty() {
            let trimmed = remote_unc.trim().trim_end_matches(['\\', '/']);
            if let Some(share) = trimmed.rsplit(['\\', '/']).next().filter(|x| !x.is_empty()) {
                return format!("{share} ({}:)", (b[0] as char).to_ascii_uppercase());
            }
        }
        return display_path.to_string();
    }
    display_path
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .filter(|x| !x.is_empty())
        .map(String::from)
        .unwrap_or_else(|| display_path.to_string())
}

pub(super) fn format_count_with_commas(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(*ch as char);
    }
    out
}

fn next_rescan_interval(mins: u64) -> u64 {
    match mins {
        360 => 1440,
        1440 => 60,
        60 => 0,
        _ => 360,
    }
}

fn format_rescan_interval_label(mins: u64) -> String {
    match mins {
        0 => i18n::t_or_str("", "仅手动同步", "Manual only"),
        60 => i18n::t_or_str("", "每 1 小时", "Every 1h"),
        360 => i18n::t_or_str("", "每 6 小时", "Every 6h"),
        1440 => i18n::t_or_str("", "每 24 小时", "Every 24h"),
        other => fmt_bilingual(
            "每 {{mins}} 分钟",
            "Every {{mins}}m",
            &[("mins", &other.to_string())],
        ),
    }
}

impl SettingsAppView {
    pub(super) fn drain_folder_index_browse_queue(&mut self, cx: &mut Context<Self>) {
        let items: Vec<Value> = FOLDER_INDEX_BROWSE_QUEUE
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default();
        for v in items {
            if v.get("canceled")
                .or_else(|| v.get("cancelled"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                continue;
            }
            let Some(raw_path) = v
                .get("selectedPath")
                .or_else(|| v.get("path"))
                .or_else(|| v.get("filePath"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            let Some(norm_path) = normalize_indexed_folder_path(raw_path) else {
                self.toast_text = Some((
                    i18n::t_or_str(
                        "",
                        "所选路径格式无效，请选择有效目录或 UNC 共享路径",
                        "Invalid folder path; select a valid directory or UNC share",
                    ),
                    true,
                ));
                cx.notify();
                continue;
            };
            let vk = folder_volume_key(&norm_path);
            let mut next_folders: Vec<Value> = self
                .domains
                .get("search")
                .and_then(|d| d.get("indexedFolders"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            if next_folders.len() >= MAX_INDEXED_FOLDERS {
                self.toast_text = Some((
                    fmt_bilingual(
                        "自定义/网络索引目录数量已达上限（{{max}} 条）",
                        "Indexed folder limit reached ({{max}} entries)",
                        &[("max", &MAX_INDEXED_FOLDERS.to_string())],
                    ),
                    true,
                ));
                cx.notify();
                continue;
            }
            let already = next_folders.iter().any(|item| {
                item.get("path")
                    .and_then(Value::as_str)
                    .and_then(normalize_indexed_folder_path)
                    .is_some_and(|p| folder_volume_key(&p).eq_ignore_ascii_case(&vk))
            });
            if already {
                self.toast_text = Some((
                    i18n::t_or_str(
                        "",
                        "该目录或网络共享已在索引列表中",
                        "This folder or network share is already indexed",
                    ),
                    false,
                ));
                cx.notify();
                continue;
            }
            let is_unc = norm_path.starts_with(r"\\");
            let label = derive_folder_label(&norm_path, "");
            next_folders.push(json!({
                "id": vk,
                "path": norm_path,
                "displayLabel": label,
                "remoteUnc": "",
                "isNetworkDrive": is_unc,
                "enabled": true,
                "monitorChanges": true,
                "rescanIntervalMinutes": 360
            }));
            let dom = self.domains.entry("search".into()).or_insert_with(|| json!({}));
            write_dotted_value(dom, "indexedFolders", json!(next_folders));
            self.invoke_host_action_and_refresh(
                "search.saveSettings",
                json!({ "indexedFolders": next_folders }),
                fmt_bilingual(
                    "已添加索引目录：{{path}}",
                    "Added indexed folder: {{path}}",
                    &[("path", &norm_path)],
                ),
                "search",
                cx,
            );
        }
    }

    /// 渲染 Issue #452 自定义快捷方式目录管理卡片（离线递归多级子目录，不唤醒 MFT 服务）
    pub(super) fn render_custom_shortcut_dirs_card(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const MAX_CUSTOM_SHORTCUT_DIRS: usize = 32;
        let inp = self.get_or_create_input(
            "srch-custom-shortcut-dir-input",
            &i18n::t_or_str(
                "",
                "输入或粘贴快捷方式目录路径（如 D:\\MyApps\\Shortcuts，支持分号批量）...",
                "Enter or paste shortcut directory path (e.g. D:\\MyApps\\Shortcuts)...",
            ),
            window,
            cx,
        );
        let search_dom = self.domains.get("search");
        let dirs: Vec<String> = search_dom
            .and_then(|v| v.get("customShortcutDirs"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let indexed_count = search_dom
            .and_then(|v| v.get("customShortcutIndexedCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let dirs_len = dirs.len();
        let dirs_for_add = dirs.clone();
        let inp_for_add = inp.clone();
        let idx_str = indexed_count.to_string();
        let dirs_str = dirs_len.to_string();
        let expanded = self
            .ui_flags
            .get("srch_custom_shortcut_dirs_exp")
            .copied()
            .unwrap_or(matches!(self.view_mode, SettingsViewMode::Advanced));
        let count_badge = if indexed_count > 0 {
            SharedString::from(fmt_bilingual(
                "{{dirs}} 目录 · {{count}} 项",
                "{{dirs}} dirs · {{count}} items",
                &[("dirs", &dirs_str), ("count", &idx_str)],
            ))
        } else {
            SharedString::from(format!("{dirs_len} / {MAX_CUSTOM_SHORTCUT_DIRS}"))
        };

        let body: Option<AnyElement> = if expanded {
            Some(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .p(px(15.0))
                    .gap(px(10.0))
                    .when(!dirs.is_empty(), |card| {
                        card.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(dirs.iter().enumerate().map(|(idx, dir_path)| {
                                    let rm_path = dir_path.clone();
                                    let rm_list = dirs.clone();
                                    let rm_tip = i18n::t_or("", "移出自定义快捷方式目录", "Remove shortcut directory");
                                    removable_entity_chip(
                                        "folder-open",
                                        dir_path.clone(),
                                        true,
                                        360.0,
                                        pal,
                                        entity_chip_remove_btn(
                                            SharedString::from(format!("srch-cshortcut-rm-{idx}")),
                                            pal,
                                        )
                                        .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let next: Vec<String> = rm_list
                                                .iter()
                                                .filter(|p| !p.eq_ignore_ascii_case(&rm_path))
                                                .cloned()
                                                .collect();
                                            let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "customShortcutDirs", json!(next));
                                            this.invoke_host_action_and_refresh(
                                                "search.saveSettings",
                                                json!({ "customShortcutDirs": next }),
                                                i18n::t_or_str(
                                                    "",
                                                    "已移出自定义快捷方式目录",
                                                    "Removed custom shortcut directory",
                                                ),
                                                "search",
                                                cx,
                                            );
                                        })),
                                    )
                                })),
                        )
                    })
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.0))
                            .child(div().flex_1().min_w_0().child(t3k_input(&inp, BTN_H_STANDARD).cleanable(true)))
                            .child(
                                std_button(
                                    "srch-cshortcut-browse",
                                    i18n::t_or_str("", "浏览目录...", "Browse..."),
                                    BTN_H_STANDARD,
                                )
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !is_ipc_connected() {
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "请从主程序启动以浏览选择自定义快捷方式目录",
                                                "Launch from Tools3000 main app to browse folders",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    }
                                    let dirty = this.async_dirty.clone();
                                    call_rpc("settings", "search.browseExcludeDirectory", json!({}), move |v| {
                                        push_control_async("srch_browse_custom_shortcut_dir", v, &dirty);
                                    });
                                    this.notify_async_dirty();
                                })),
                            )
                            .child(
                                std_button(
                                    "srch-cshortcut-add",
                                    i18n::t_or_str("", "添加目录", "Add"),
                                    BTN_H_STANDARD,
                                )
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("plus"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let raw = inp_for_add.read(cx).value().to_string();
                                    let parsed = parse_multi_windows_paths(&raw);
                                    if parsed.is_empty() {
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "请输入或选择有效的快捷方式目录路径",
                                                "Enter or select a valid shortcut directory path",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    }
                                    let (next, added, dup, capped) = merge_excluded_paths(
                                        &dirs_for_add,
                                        &parsed,
                                        MAX_CUSTOM_SHORTCUT_DIRS,
                                    );
                                    inp_for_add.update(cx, |s, cx| s.set_value("", window, cx));
                                    if added > 0 {
                                        let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "customShortcutDirs", json!(next));
                                        let added_str = added.to_string();
                                        this.invoke_host_action_and_refresh(
                                            "search.saveSettings",
                                            json!({ "customShortcutDirs": next }),
                                            fmt_bilingual(
                                                "已添加 {{count}} 个自定义快捷方式目录并后台扫描",
                                                "Added {{count}} custom shortcut directories",
                                                &[("count", &added_str)],
                                            ),
                                            "search",
                                            cx,
                                        );
                                    } else if capped {
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "自定义快捷方式目录已达 32 个上限",
                                                "Reached maximum of 32 custom shortcut directories",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                    } else if dup > 0 {
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "所输入目录已在自定义快捷方式列表中",
                                                "Directory is already in custom shortcut directories",
                                            ),
                                            false,
                                        ));
                                        cx.notify();
                                    }
                                })),
                            ),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };

        collapsible_section_card(
            "srch-cshortcut-card-toggle",
            "folder-input",
            i18n::t_or("", "自定义快捷方式目录", "Custom Shortcut Directories"),
            Some(i18n::t_or(
                "",
                "离线递归扫描指定目录内的快捷方式，参与启动器置顶排序",
                "Recursively indexes shortcuts offline with Launcher-First priority",
            )),
            Some(count_badge),
            expanded,
            pal,
            cx.listener(move |this, _, _, cx| {
                this.ui_flags
                    .insert("srch_custom_shortcut_dirs_exp".into(), !expanded);
                cx.notify();
            }),
            body,
        )
    }

    /// 渲染 3.5 网络路径 (UNC / NAS) 与自定义目录索引卡片 (Issue #363)
    pub(super) fn render_search_indexed_folders_card(
        &self,
        pal: GpuiPalette,
        srch_indexed_folder_inp: &Entity<InputState>,
        indexed_folders: &[Value],
        indexed_folder_statuses: &[Value],
        cx: &mut Context<Self>,
    ) -> Div {
        let folders_len = indexed_folders.len();
        let has_enabled_folders = indexed_folders
            .iter()
            .any(|f| f.get("enabled").and_then(Value::as_bool).unwrap_or(true));
        let folders_add = indexed_folders.to_vec();
        let folder_inp_save = srch_indexed_folder_inp.clone();
        elevated_card(pal)
            .p(px(16.0))
            .gap(px(11.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        lucide_svg("network", 15.0)
                                            .flex_shrink_0()
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_SUBHEAD,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::t_or(
                                                "",
                                                "网络路径 (UNC / NAS) 与自定义目录索引",
                                                "Network Paths (UNC / NAS) & Custom Folder Indexing",
                                            )),
                                    )
                                    .child(micro_tag(
                                        format!("{folders_len} / {MAX_INDEXED_FOLDERS}"),
                                        folders_len > 0,
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "支持群晖 / 威联通 / fnOS / Samba 共享路径（\\\\服务器\\共享目录）、映射网盘及任意本地目录实时监听",
                                        "Supports Synology / QNAP / fnOS / Samba shares (\\\\server\\share), mapped drives, and custom folders",
                                    )),
                            ),
                    )
                    .when(has_enabled_folders, |r| {
                        r.child(
                            std_button(
                                "srch-folders-sync-all",
                                i18n::t_or_str("", "全部立即同步", "Sync All Now"),
                                BTN_H_COMPACT,
                            )
                            .outline()
                            .icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action_and_refresh(
                                    "search.syncIndexedFolder",
                                    json!({}),
                                    i18n::t_or_str(
                                        "",
                                        "已触发全部网络路径与自定义目录同步校准",
                                        "Triggered sync calibration for all indexed folders",
                                    ),
                                    "search",
                                    cx,
                                );
                            })),
                        )
                    }),
            )
            // 输入 UNC 路径 + 浏览目录 + 添加索引
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(t3k_input(srch_indexed_folder_inp, BTN_H_STANDARD).cleanable(true)),
                    )
                    .child(
                        std_button(
                            "srch-folder-browse",
                            i18n::t_or_str("", "浏览目录", "Browse Folder"),
                            BTN_H_STANDARD,
                        )
                        .flex_shrink_0()
                        .outline()
                        .icon(t3k_btn_icon("folder-open"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !is_ipc_connected() {
                                this.toast_text = Some((
                                    i18n::t_or_str(
                                        "",
                                        "请从主程序启动以浏览选择要索引的目录",
                                        "Launch from the main app to browse and select a folder",
                                    ),
                                    true,
                                ));
                                cx.notify();
                                return;
                            }
                            let dirty = this.async_dirty.clone();
                            call_rpc(
                                "settings",
                                "search.browseExcludeDirectory",
                                json!({}),
                                move |v| {
                                    push_folder_index_browse_result(v, &dirty);
                                },
                            );
                            this.notify_async_dirty();
                        })),
                    )
                    .child(
                        std_button(
                            "srch-folder-add",
                            i18n::t_or_str("", "添加索引", "Add Index"),
                            BTN_H_STANDARD,
                        )
                        .flex_shrink_0()
                        .primary()
                        .icon(t3k_btn_icon("plus"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let raw = folder_inp_save.read(cx).value().to_string();
                            let Some(norm_path) = normalize_indexed_folder_path(&raw) else {
                                this.toast_text = Some((
                                    i18n::t_or_str(
                                        "",
                                        "请输入有效的 UNC 网络路径（如 \\\\192.168.1.10\\Media）或完整目录路径",
                                        "Enter a valid UNC path (e.g. \\\\192.168.1.10\\Media) or full folder path",
                                    ),
                                    true,
                                ));
                                cx.notify();
                                return;
                            };
                            let mut next_folders = folders_add.clone();
                            if next_folders.len() >= MAX_INDEXED_FOLDERS {
                                this.toast_text = Some((
                                    fmt_bilingual(
                                        "自定义/网络索引目录数量已达上限（{{max}} 条）",
                                        "Indexed folder limit reached ({{max}} entries)",
                                        &[("max", &MAX_INDEXED_FOLDERS.to_string())],
                                    ),
                                    true,
                                ));
                                cx.notify();
                                return;
                            }
                            let vk = folder_volume_key(&norm_path);
                            let dup = next_folders.iter().any(|item| {
                                item.get("path")
                                    .and_then(Value::as_str)
                                    .and_then(normalize_indexed_folder_path)
                                    .is_some_and(|p| folder_volume_key(&p).eq_ignore_ascii_case(&vk))
                            });
                            if dup {
                                this.toast_text = Some((
                                    i18n::t_or_str(
                                        "",
                                        "该目录或网络共享已在索引列表中",
                                        "This folder or network share is already indexed",
                                    ),
                                    false,
                                ));
                                cx.notify();
                                return;
                            }
                            let is_unc = norm_path.starts_with(r"\\");
                            let label = derive_folder_label(&norm_path, "");
                            next_folders.push(json!({
                                "id": vk,
                                "path": norm_path,
                                "displayLabel": label,
                                "remoteUnc": "",
                                "isNetworkDrive": is_unc,
                                "enabled": true,
                                "monitorChanges": true,
                                "rescanIntervalMinutes": 360
                            }));
                            folder_inp_save.update(cx, |s, cx| s.set_value("", window, cx));
                            let dom = this
                                .domains
                                .entry("search".into())
                                .or_insert_with(|| json!({}));
                            write_dotted_value(dom, "indexedFolders", json!(next_folders));
                            this.invoke_host_action_and_refresh(
                                "search.saveSettings",
                                json!({ "indexedFolders": next_folders }),
                                fmt_bilingual(
                                    "已添加索引目录：{{path}}",
                                    "Added indexed folder: {{path}}",
                                    &[("path", &norm_path)],
                                ),
                                "search",
                                cx,
                            );
                        })),
                    ),
            )
            // 列表展示区
            .child(if indexed_folders.is_empty() {
                h_dir()
                    .p(px(12.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(10.0))
                    .items_center()
                    .child(
                        lucide_svg("folder-plus", 16.0)
                            .flex_shrink_0()
                            .text_color(pal.text_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or(
                                "",
                                "尚未添加网络路径或自定义目录。可勾选上方映射网络盘，或在此输入 \\\\NAS\\共享目录 / 点击「浏览目录」加入。",
                                "No network paths or custom folders added yet. Check a mapped drive above, enter \\\\NAS\\Share, or browse to add.",
                            )),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .overflow_hidden()
                    .children(indexed_folders.iter().enumerate().map(|(fi, item)| {
                        let f_path = item
                            .get("path")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let f_norm = normalize_indexed_folder_path(&f_path)
                            .unwrap_or_else(|| f_path.clone());
                        let f_vk = folder_volume_key(&f_norm);
                        let f_id = item
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&f_vk)
                            .to_string();
                        let f_unc = item
                            .get("remoteUnc")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let f_label = item
                            .get("displayLabel")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .unwrap_or_else(|| derive_folder_label(&f_norm, &f_unc));
                        let f_is_net = item
                            .get("isNetworkDrive")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                            || f_norm.starts_with(r"\\");
                        let f_enabled = item
                            .get("enabled")
                            .and_then(Value::as_bool)
                            .unwrap_or(true);
                        let f_interval = item
                            .get("rescanIntervalMinutes")
                            .and_then(Value::as_u64)
                            .unwrap_or(360);

                        let st_entry = indexed_folder_statuses.iter().find(|s| {
                            s.get("volumeKey")
                                .and_then(Value::as_str)
                                .is_some_and(|k| k.eq_ignore_ascii_case(&f_vk))
                                || s.get("id")
                                    .and_then(Value::as_str)
                                    .is_some_and(|k| k.eq_ignore_ascii_case(&f_id))
                        });
                        let st_phase = if !f_enabled {
                            "paused"
                        } else {
                            st_entry
                                .and_then(|s| s.get("phase"))
                                .and_then(Value::as_str)
                                .unwrap_or("idle")
                        };
                        let st_scanned = st_entry
                            .and_then(|s| s.get("scannedCount"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let st_files = st_entry
                            .and_then(|s| s.get("fileCount"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let st_has_cache = st_entry
                            .and_then(|s| s.get("hasCachedIndex"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let st_last_sync = st_entry
                            .and_then(|s| s.get("lastSyncEpochSec"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0);

                        let (badge_txt, badge_color) = match st_phase {
                            "watching" => (
                                i18n::t_or_str("", "实时监听中", "Watching"),
                                pal.success,
                            ),
                            "scanning" if st_scanned > 0 => (
                                fmt_bilingual(
                                    "扫描中 · {{count}} 项",
                                    "Scanning · {{count}} items",
                                    &[("count", &format_count_with_commas(st_scanned))],
                                ),
                                pal.accent,
                            ),
                            "scanning" => (
                                i18n::t_or_str("", "扫描中...", "Scanning..."),
                                pal.accent,
                            ),
                            "loading_cache" => (
                                i18n::t_or_str("", "载入缓存...", "Loading Cache..."),
                                pal.accent,
                            ),
                            "offline_cached" if st_has_cache => (
                                i18n::t_or_str("", "离线 · 缓存可用", "Offline · Cached"),
                                pal.warning,
                            ),
                            "offline_cached" => (
                                i18n::t_or_str("", "离线 · 待重连", "Offline · Reconnecting"),
                                pal.warning,
                            ),
                            "paused" => (
                                i18n::t_or_str("", "已暂停", "Paused"),
                                pal.text_muted,
                            ),
                            _ => (
                                i18n::t_or_str("", "按需待机", "Standby"),
                                pal.text_muted,
                            ),
                        };

                        let meta_summary = {
                            let cnt_part = fmt_bilingual(
                                "{{count}} 项",
                                "{{count}} items",
                                &[("count", &format_count_with_commas(st_files))],
                            );
                            let sync_part = if st_last_sync > 0 {
                                fmt_bilingual(
                                    "上次同步 {{time}}",
                                    "Synced {{time}}",
                                    &[("time", &format_unix_timestamp(st_last_sync as i64))],
                                )
                            } else {
                                i18n::t_or_str("", "尚未同步", "Not synced yet")
                            };
                            format!("{cnt_part} · {sync_part}")
                        };

                        let list_cycle = indexed_folders.to_vec();
                        let list_toggle = indexed_folders.to_vec();
                        let list_del = indexed_folders.to_vec();
                        let vk_cycle = f_vk.clone();
                        let vk_sync = f_vk.clone();
                        let vk_toggle = f_vk.clone();
                        let vk_del = f_vk.clone();
                        let label_sync = f_label.clone();
                        let label_toggle = f_label.clone();
                        let label_del = f_label.clone();
                        let next_iv = next_rescan_interval(f_interval);
                        let path_subtitle = if !f_unc.is_empty() && !f_unc.eq_ignore_ascii_case(&f_norm) {
                            format!("{}  ->  {}", ltr_isolate(&f_norm), ltr_isolate(&f_unc))
                        } else {
                            ltr_isolate(&f_norm).to_string()
                        };

                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(12.0))
                            .py(px(10.0))
                            .when(fi > 0, |r| r.border_t_1().border_color(pal.divider))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w(px(220.0))
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(
                                        lucide_svg(
                                            if f_is_net { "network" } else { "folder" },
                                            15.0,
                                        )
                                        .flex_shrink_0()
                                        .text_color(if f_enabled {
                                            pal.accent_text
                                        } else {
                                            pal.text_muted
                                        }),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(2.5))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!("srch-fld-lbl-{fi}")),
                                                            f_label.clone(),
                                                            12.8,
                                                            FontWeight::SEMIBOLD,
                                                            if f_enabled {
                                                                pal.text_primary
                                                            } else {
                                                                pal.text_muted
                                                            },
                                                        )
                                                        .max_w(px(220.0)),
                                                    )
                                                    .child(calm_dot_badge(badge_txt, badge_color, pal)),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_start_dir()
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(path_subtitle),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_start_dir()
                                                    .tabular_nums()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(meta_summary),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        std_button(
                                            SharedString::from(format!("srch-fld-iv-{fi}")),
                                            format_rescan_interval_label(f_interval),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("clock"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = list_cycle.clone();
                                            for row in &mut next {
                                                let matched = row
                                                    .get("path")
                                                    .and_then(Value::as_str)
                                                    .and_then(normalize_indexed_folder_path)
                                                    .is_some_and(|p| {
                                                        folder_volume_key(&p)
                                                            .eq_ignore_ascii_case(&vk_cycle)
                                                    });
                                                if matched {
                                                    if let Some(obj) = row.as_object_mut() {
                                                        obj.insert(
                                                            "rescanIntervalMinutes".into(),
                                                            json!(next_iv),
                                                        );
                                                    }
                                                    break;
                                                }
                                            }
                                            let dom = this
                                                .domains
                                                .entry("search".into())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "indexedFolders", json!(next));
                                            let iv_lbl = format_rescan_interval_label(next_iv);
                                            this.invoke_host_action_and_refresh(
                                                "search.saveSettings",
                                                json!({ "indexedFolders": next }),
                                                fmt_bilingual(
                                                    "定时校准周期已切换为：{{interval}}",
                                                    "Rescan schedule changed to: {{interval}}",
                                                    &[("interval", &iv_lbl)],
                                                ),
                                                "search",
                                                cx,
                                            );
                                        })),
                                    )
                                    .when(f_enabled, |r| {
                                        r.child(
                                            std_button(
                                                SharedString::from(format!("srch-fld-sync-{fi}")),
                                                i18n::t_or_str("", "立即同步", "Sync Now"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("refresh-cw"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.syncIndexedFolder",
                                                    json!({ "id": vk_sync }),
                                                    fmt_bilingual(
                                                        "已触发「{{name}}」立即同步",
                                                        "Triggered immediate sync for \"{{name}}\"",
                                                        &[("name", &label_sync)],
                                                    ),
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                        )
                                    })
                                    .child(
                                        Switch::new(SharedString::from(format!("srch-fld-sw-{fi}")))
                                            .checked(f_enabled)
                                            .on_change(cx.listener(move |this, next_en, _, cx| {
                                                let mut next = list_toggle.clone();
                                                for row in &mut next {
                                                    let matched = row
                                                        .get("path")
                                                        .and_then(Value::as_str)
                                                        .and_then(normalize_indexed_folder_path)
                                                        .is_some_and(|p| {
                                                            folder_volume_key(&p)
                                                                .eq_ignore_ascii_case(&vk_toggle)
                                                        });
                                                    if matched {
                                                        if let Some(obj) = row.as_object_mut() {
                                                            obj.insert("enabled".into(), json!(*next_en));
                                                        }
                                                        break;
                                                    }
                                                }
                                                let dom = this
                                                    .domains
                                                    .entry("search".into())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "indexedFolders", json!(next));
                                                let toast = if *next_en {
                                                    fmt_bilingual(
                                                        "已启用「{{name}}」索引",
                                                        "Enabled indexing for \"{{name}}\"",
                                                        &[("name", &label_toggle)],
                                                    )
                                                } else {
                                                    fmt_bilingual(
                                                        "已暂停「{{name}}」索引（缓存已保留）",
                                                        "Paused indexing for \"{{name}}\" (cache retained)",
                                                        &[("name", &label_toggle)],
                                                    )
                                                };
                                                this.invoke_host_action_and_refresh(
                                                    "search.saveSettings",
                                                    json!({ "indexedFolders": next }),
                                                    toast,
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        ctrl_flat_trash_button(
                                            SharedString::from(format!("srch-fld-del-{fi}")),
                                            i18n::t_or_str("", "删除索引目录", "Remove indexed folder"),
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = list_del.clone();
                                            next.retain(|row| {
                                                !row.get("path")
                                                    .and_then(Value::as_str)
                                                    .and_then(normalize_indexed_folder_path)
                                                    .is_some_and(|p| {
                                                        folder_volume_key(&p)
                                                            .eq_ignore_ascii_case(&vk_del)
                                                    })
                                            });
                                            let dom = this
                                                .domains
                                                .entry("search".into())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "indexedFolders", json!(next));
                                            this.invoke_host_action_and_refresh(
                                                "search.saveSettings",
                                                json!({ "indexedFolders": next }),
                                                fmt_bilingual(
                                                    "已移除索引目录「{{name}}」",
                                                    "Removed indexed folder \"{{name}}\"",
                                                    &[("name", &label_del)],
                                                ),
                                                "search",
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                    }))
                    .into_any_element()
            })
            // 底部安心说明
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        lucide_svg("info", 13.5)
                            .flex_shrink_0()
                            .text_color(pal.text_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or(
                                "",
                                "使用当前用户凭据在本地会话安全扫描并离线缓存，断网不清空索引、重连自动恢复。",
                                "Scans safely in your user session with Windows credentials and offline cache; disconnecting never clears the index and reconnecting auto-resumes.",
                            )),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multibyte_folder_paths_normalize_without_panic() {
        // 含第 8 字节落在多字节字符中间的路径
        for (raw, expected) in [
            (r"\\nas\中文共享", r"\\nas\中文共享"),
            (r"\\服务器\共享\", r"\\服务器\共享"),
            ("//nas/中文共享", r"\\nas\中文共享"),
            (r"D:\资料", r"D:\资料"),
            (r"C:\写真", r"C:\写真"),
            (r"\\?\C:\日本語", r"C:\日本語"),
            (r"\\?\unc\nas\中文", r"\\nas\中文"),
        ] {
            assert_eq!(
                normalize_indexed_folder_path(raw).as_deref(),
                Some(expected),
                "{raw}"
            );
        }
    }
}
