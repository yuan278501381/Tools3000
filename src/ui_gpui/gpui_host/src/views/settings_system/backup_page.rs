// ─────────────────────────────────────────────────────────────────────────────
// settings_system/backup_page.rs — 独立「备份与同步」一级设置页 (backup)
//
// 职责：
//   1. 顶栏状态总览条（云同步通道状态、端到端加密徽章、本机数据目录一键直达与刷新）；
//   2. 挂载统一 .t3kpack v2 本地备份/迁移与三通道云端加密同步工作台；
//   3. 全页承接外部 .t3kpack / .t3kbak 拖拽预检还原（OLE + UIPI 统一路径）。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    /// 独立「备份与同步」一级设置页工作台 (`backup`)
    pub(in crate::views::settings_view) fn render_backup_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if is_ipc_connected()
            && self.backup_settings_cached().is_none()
            && !self
                .ui_flags
                .get("backup_settings_requested")
                .copied()
                .unwrap_or(false)
        {
            self.ui_flags
                .insert("backup_settings_requested".into(), true);
            self.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
        }

        let data_dir = self
            .domains
            .get("general")
            .and_then(|v| v.get("dataDirectory"))
            .and_then(Value::as_str)
            .or_else(|| self.stats_perf.system_info.get("dataDirectory").and_then(Value::as_str))
            .unwrap_or("%APPDATA%\\Tools3000")
            .to_string();

        let (sync_color, sync_label) = if self.backup_page.backup_enabled {
            let lbl = match self.backup_page.backup_provider.as_str() {
                "webdav" => i18n::tr_zh_str("已启用 · WebDAV 网盘"),
                "s3" => i18n::tr_zh_str("已启用 · S3 对象存储"),
                _ => i18n::tr_zh_str("已启用 · 本地同步盘"),
            };
            (pal.success, lbl)
        } else {
            (pal.text_muted, i18n::tr_zh_str("未启用云端同步"))
        };

        let e2ee_active = self.backup_page.backup_encrypt || self.backup_page.backup_local_export_encrypt;
        let (enc_color, enc_label) = if e2ee_active {
            (pal.accent_text, i18n::tr_zh_str("AES-256-GCM 端到端加密已开启"))
        } else {
            (pal.text_muted, i18n::tr_zh_str("未开启端到端加密"))
        };

        let data_dir_open = data_dir.clone();
        let data_dir_display = ltr_isolate(&data_dir);

        let hero_strip = elevated_card(pal)
            .p(px(14.0))
            .gap(px(10.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(status_pill(sync_color, sync_label, pal))
                            .child(status_pill(enc_color, enc_label, pal)),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                std_button(
                                    "bak-hero-open-datadir",
                                    i18n::tr_zh_str("打开数据目录"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action(
                                        "system.openFolder",
                                        json!({ "path": data_dir_open }),
                                        i18n::tr_zh_str("已打开 Tools3000 配置与数据目录"),
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                icon_button(
                                    "bak-hero-refresh",
                                    "refresh-cw",
                                    "刷新备份与同步状态",
                                    BTN_H_COMPACT,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.fetch_rpc_into(
                                        "_backup_settings",
                                        "backup.getSettings",
                                        json!({}),
                                        cx,
                                    );
                                    this.fetch_rpc_into(
                                        "_system_info",
                                        "app.getSystemInfo",
                                        json!({}),
                                        cx,
                                    );
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("已刷新备份与同步状态"),
                                        false,
                                    ));
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(6.0))
                            .min_w_0()
                            .child(lucide_svg("hard-drive", 13.0).text_color(pal.text_muted))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .font_family(cached_mono_font_family())
                                    .truncate()
                                    .child(data_dir_display),
                            ),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str(
                                "支持将 .t3kpack / .t3kbak 备份包直接拖入本页预检还原",
                            )),
                    ),
            );

        let cloud_card = self.render_cloud_backup_card(pal, is_narrow, cx);

        v_flex()
            .w_full()
            .gap(px(14.0))
            .on_drop::<gpui_kit::ExternalPaths>(cx.listener(|this, paths: &gpui_kit::ExternalPaths, window, cx| {
                if let Some(pkg) = paths.paths().iter().find(|p| {
                    let lower = p.to_string_lossy().to_ascii_lowercase();
                    lower.ends_with(".t3kpack") || lower.ends_with(".t3kbak")
                }) {
                    this.handle_backup_dropped_package_path(pkg, window, cx);
                } else {
                    this.toast_text = Some((
                        i18n::tr_zh_str("请拖入 .t3kpack 或 .t3kbak 格式的 Tools3000 备份包"),
                        true,
                    ));
                    cx.notify();
                }
            }))
            .child(hero_strip)
            .child(cloud_card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_page_ensures_all_12_backup_lazy_inputs_across_all_view_modes() {
        let all_backup_slots = [
            LazyInputSlot::BackupFolder,
            LazyInputSlot::BackupWebdavUrl,
            LazyInputSlot::BackupWebdavUser,
            LazyInputSlot::BackupWebdavPass,
            LazyInputSlot::BackupS3Endpoint,
            LazyInputSlot::BackupS3Region,
            LazyInputSlot::BackupS3Bucket,
            LazyInputSlot::BackupS3Prefix,
            LazyInputSlot::BackupS3Ak,
            LazyInputSlot::BackupS3Sk,
            LazyInputSlot::BackupPassphrase,
            LazyInputSlot::BackupRestorePass,
        ];
        for is_simple in [true, false] {
            let needed = SettingsAppView::required_lazy_inputs_for_context(
                "backup", is_simple, false, false, false,
            );
            for slot in all_backup_slots {
                assert!(
                    needed.contains(&slot),
                    "backup page (is_simple={}) must ensure {:?}",
                    is_simple,
                    slot
                );
            }
        }
        // general 页解耦后不再冗余持有备份槽位，但仍持有全局排除输入
        let gen_needed = SettingsAppView::required_lazy_inputs_for_context(
            "general", false, false, false, false,
        );
        assert!(gen_needed.contains(&LazyInputSlot::GlobalExcl));
        assert!(!gen_needed.contains(&LazyInputSlot::BackupFolder));
    }

    #[test]
    fn all_settings_pages_lazy_input_references_are_covered_by_active_context_ssot() {
        // 源码级防回退契约：确保任何页面调用 `.lazy_input(LazyInputSlot::X)` 都 100% 在
        // `required_lazy_inputs_for_context` 中注册，彻底杜绝切页时 `.expect()` PANIC！
        let views_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("views");
        let page_files: &[(&str, &str, bool)] = &[
            ("settings_system/general.rs", "general", false),
            ("settings_system/backup.rs", "backup", false),
            ("settings_system/backup_page.rs", "backup", false),
            ("settings_system/workflows.rs", "workflows", false),
            ("settings_system/workflows_modal.rs", "workflows", false),
            ("settings_system/workflows_picker.rs", "workflows", false),
            ("settings_media/todo_settings.rs", "todo", false),
            ("settings_media/capture.rs", "capture", false),
            ("settings_media/capture_history.rs", "history", false),
            ("settings_media/text_expander.rs", "text_expander", false),
            ("settings_pages_wm_tabs.rs", "window_manager", false),
            ("settings_control/trigger_corners.rs", "hotcorner", false),
            ("settings_control/trigger_corners_stage.rs", "hotcorner", false),
            ("settings_control/keyboard_remapper.rs", "keyboard_remapper", false),
            ("settings_control/keyboard_remapper_macro.rs", "keyboard_remapper", false),
            ("settings_control/search.rs", "search", false),
            ("settings_control/dialog_enhancer.rs", "dialog_enhancer", false),
            ("settings_control/remote_boost.rs", "remote_boost", false),
            ("settings_modals/feedback.rs", "general", true),
        ];

        for &(rel, page, feedback_modal) in page_files {
            let full = views_root.join(rel);
            let raw = std::fs::read_to_string(&full)
                .unwrap_or_else(|e| panic!("failed to read {}: {}", full.display(), e));
            let src = raw.split("#[cfg(test)]").next().unwrap_or(raw.as_str());
            let needed = SettingsAppView::required_lazy_inputs_for_context(
                page, false, true, true, feedback_modal,
            );
            let needed_names: Vec<String> = needed.iter().map(|s| format!("{:?}", s)).collect();
            let mut rest = src;
            while let Some(pos) = rest.find(".lazy_input(") {
                rest = &rest[pos + ".lazy_input(".len()..];
                if let Some(slot_pos) = rest.find("LazyInputSlot::") {
                    let after = &rest[slot_pos + "LazyInputSlot::".len()..];
                    let slot_name: String = after
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    assert!(
                        needed_names.contains(&slot_name),
                        "文件 {} 引用了 .lazy_input(LazyInputSlot::{})，但页面 {:?} 未在 required_lazy_inputs_for_context 中注册 (已注册: {:?})",
                        rel, slot_name, page, needed_names
                    );
                }
            }
        }
    }
}
