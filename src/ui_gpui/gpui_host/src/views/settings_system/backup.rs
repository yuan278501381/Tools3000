// ─────────────────────────────────────────────────────────────────────────────
// settings_system/backup.rs — 统一 .t3kpack v2 备份作用域、本地单文件导入导出与三通道加密云同步
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ipc_errors::friendly_backend_error;

/// 单张剪贴板图片体积上限档位（KB，对齐 ConfigBackupTypes.h 护栏）
const CLIP_MAX_IMAGE_KB_PRESETS: &[(i32, &str)] = &[
    (512, "512 KB"),
    (2048, "2 MB"),
    (5120, "5 MB"),
];

/// 剪贴板图片总量上限档位（MB，对齐 ConfigBackupTypes.h 护栏）
const CLIP_MAX_TOTAL_MB_PRESETS: &[(i32, &str)] = &[
    (8, "8 MB"),
    (16, "16 MB"),
    (32, "32 MB"),
];

/// 判断快照文件名是否为加密格式（兼容 .enc.t3kpack / .enc.t3kbak / 历史 .enc）
pub(super) fn is_encrypted_snapshot_filename(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.ends_with(".enc.t3kpack")
        || lower.ends_with(".enc.t3kbak")
        || lower.ends_with(".enc")
        || lower.contains(".enc.")
}

/// 解析快照格式版本徽章（纯 ASCII 协议标识）
pub(super) fn snapshot_format_badge(name: &str) -> Option<&'static str> {
    let lower = name.trim().to_ascii_lowercase();
    if lower.ends_with(".t3kpack") {
        Some("v2 .t3kpack")
    } else if lower.ends_with(".t3kbak") {
        Some("v1 .t3kbak")
    } else {
        None
    }
}

/// 从完整路径提取文件名（兼容 Windows 反斜杠与 POSIX 正斜杠）
pub(super) fn extract_file_basename(path: &str) -> &str {
    path.rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
}

/// 统一备份作用域值对象（纯数据结构，用于与后端 ConfigBackupTypes::BackupScope 双向编解码及单元测试）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BackupScopeDraft {
    pub(super) include_settings: bool,
    pub(super) include_gesture_scripts: bool,
    pub(super) include_todo: bool,
    pub(super) include_clipboard: bool,
    pub(super) include_api_secrets: bool,
    pub(super) preserve_machine_local_paths: bool,
    pub(super) clipboard_text: bool,
    pub(super) clipboard_color: bool,
    pub(super) clipboard_image: bool,
    pub(super) clipboard_file: bool,
    pub(super) clipboard_max_image_kb: i32,
    pub(super) clipboard_max_total_image_mb: i32,
    pub(super) clipboard_max_items: i32,
}

impl Default for BackupScopeDraft {
    fn default() -> Self {
        Self {
            include_settings: true,
            include_gesture_scripts: true,
            include_todo: true,
            include_clipboard: false,
            include_api_secrets: false,
            preserve_machine_local_paths: true,
            clipboard_text: true,
            clipboard_color: true,
            clipboard_image: false,
            clipboard_file: false,
            clipboard_max_image_kb: 2048,
            clipboard_max_total_image_mb: 16,
            clipboard_max_items: 500,
        }
    }
}

impl BackupScopeDraft {
    pub(super) fn to_json(self) -> Value {
        json!({
            "includeSettings": self.include_settings,
            "includeGestureScripts": self.include_gesture_scripts,
            "includeTodo": self.include_todo,
            "includeClipboard": self.include_clipboard,
            "includeApiSecrets": self.include_api_secrets,
            "preserveMachineLocalPaths": self.preserve_machine_local_paths,
            "clipboardText": self.clipboard_text,
            "clipboardColor": self.clipboard_color,
            "clipboardImage": self.clipboard_image,
            "clipboardFile": self.clipboard_file,
            "clipboardMaxImageKb": self.clipboard_max_image_kb.clamp(64, 16384),
            "clipboardMaxTotalImageMb": self.clipboard_max_total_image_mb.clamp(1, 48),
            "clipboardMaxItems": self.clipboard_max_items.clamp(10, 5000),
        })
    }

    pub(super) fn apply_from_settings(&mut self, settings: &Value) {
        let Some(sc) = settings.get("scope").and_then(Value::as_object) else {
            return;
        };
        if let Some(v) = sc.get("includeSettings").and_then(Value::as_bool) {
            self.include_settings = v;
        }
        if let Some(v) = sc.get("includeGestureScripts").and_then(Value::as_bool) {
            self.include_gesture_scripts = v;
        }
        if let Some(v) = sc.get("includeTodo").and_then(Value::as_bool) {
            self.include_todo = v;
        }
        if let Some(v) = sc.get("includeClipboard").and_then(Value::as_bool) {
            self.include_clipboard = v;
        }
        if let Some(v) = sc.get("includeApiSecrets").and_then(Value::as_bool) {
            self.include_api_secrets = v;
        }
        if let Some(v) = sc.get("preserveMachineLocalPaths").and_then(Value::as_bool) {
            self.preserve_machine_local_paths = v;
        }
        if let Some(v) = sc.get("clipboardText").and_then(Value::as_bool) {
            self.clipboard_text = v;
        }
        if let Some(v) = sc.get("clipboardColor").and_then(Value::as_bool) {
            self.clipboard_color = v;
        }
        if let Some(v) = sc.get("clipboardImage").and_then(Value::as_bool) {
            self.clipboard_image = v;
        }
        if let Some(v) = sc.get("clipboardFile").and_then(Value::as_bool) {
            self.clipboard_file = v;
        }
        if let Some(v) = sc.get("clipboardMaxImageKb").and_then(Value::as_i64) {
            self.clipboard_max_image_kb = v.clamp(64, 16384) as i32;
        }
        if let Some(v) = sc.get("clipboardMaxTotalImageMb").and_then(Value::as_i64) {
            self.clipboard_max_total_image_mb = v.clamp(1, 48) as i32;
        }
        if let Some(v) = sc.get("clipboardMaxItems").and_then(Value::as_i64) {
            self.clipboard_max_items = v.clamp(10, 5000) as i32;
        }
    }
}

impl SettingsAppView {
    fn current_backup_scope_draft(&self) -> BackupScopeDraft {
        BackupScopeDraft {
            include_settings: self.backup_page.backup_scope_settings,
            include_gesture_scripts: self.backup_page.backup_scope_gesture_scripts,
            include_todo: self.backup_page.backup_scope_todo,
            include_clipboard: self.backup_page.backup_scope_clipboard,
            include_api_secrets: self.backup_page.backup_scope_api_secrets,
            preserve_machine_local_paths: self.backup_page.backup_scope_preserve_local_paths,
            clipboard_text: self.backup_page.backup_scope_clip_text,
            clipboard_color: self.backup_page.backup_scope_clip_color,
            clipboard_image: self.backup_page.backup_scope_clip_image,
            clipboard_file: self.backup_page.backup_scope_clip_file,
            clipboard_max_image_kb: self.backup_page.backup_scope_clip_max_img_kb,
            clipboard_max_total_image_mb: self.backup_page.backup_scope_clip_max_total_mb,
            clipboard_max_items: self.backup_page.backup_scope_clip_max_items,
        }
    }

    /// 构建统一后端契约 `scope` JSON（云端同步、本地 .t3kpack 导入导出、快照还原共享 SSOT）
    pub(super) fn build_backup_scope_json(&self) -> Value {
        self.current_backup_scope_draft().to_json()
    }

    /// 从后端 `backup.getSettings` 回包的 `settings` 对象同步 `scope` 字段
    pub(in crate::views::settings_view) fn hydrate_backup_scope(&mut self, settings: &Value) {
        let mut draft = self.current_backup_scope_draft();
        draft.apply_from_settings(settings);
        self.backup_page.backup_scope_settings = draft.include_settings;
        self.backup_page.backup_scope_gesture_scripts = draft.include_gesture_scripts;
        self.backup_page.backup_scope_todo = draft.include_todo;
        self.backup_page.backup_scope_clipboard = draft.include_clipboard;
        self.backup_page.backup_scope_api_secrets = draft.include_api_secrets;
        self.backup_page.backup_scope_preserve_local_paths = draft.preserve_machine_local_paths;
        self.backup_page.backup_scope_clip_text = draft.clipboard_text;
        self.backup_page.backup_scope_clip_color = draft.clipboard_color;
        self.backup_page.backup_scope_clip_image = draft.clipboard_image;
        self.backup_page.backup_scope_clip_file = draft.clipboard_file;
        self.backup_page.backup_scope_clip_max_img_kb = draft.clipboard_max_image_kb;
        self.backup_page.backup_scope_clip_max_total_mb = draft.clipboard_max_total_image_mb;
        self.backup_page.backup_scope_clip_max_items = draft.clipboard_max_items;
    }

    fn has_any_clipboard_subtype_selected(&self) -> bool {
        self.backup_page.backup_scope_clip_text
            || self.backup_page.backup_scope_clip_color
            || self.backup_page.backup_scope_clip_image
            || self.backup_page.backup_scope_clip_file
    }

    pub(super) fn has_any_backup_scope_selected(&self) -> bool {
        self.backup_page.backup_scope_settings
            || self.backup_page.backup_scope_gesture_scripts
            || self.backup_page.backup_scope_todo
            || (self.backup_page.backup_scope_clipboard && self.has_any_clipboard_subtype_selected())
    }

    fn selected_scope_module_count(&self) -> usize {
        let mut n = 0usize;
        if self.backup_page.backup_scope_settings {
            n += 1;
        }
        if self.backup_page.backup_scope_gesture_scripts {
            n += 1;
        }
        if self.backup_page.backup_scope_todo {
            n += 1;
        }
        if self.backup_page.backup_scope_clipboard && self.has_any_clipboard_subtype_selected() {
            n += 1;
        }
        n
    }

    /// 消费本地单文件 .t3kpack 导出 / 预览解析 / 导入还原异步结果
    pub(in crate::views::settings_view) fn handle_backup_async_action(
        &mut self,
        tag: &str,
        val: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.backup_page.backup_local_busy = false;
        let cancelled = val
            .get("cancelled")
            .or_else(|| val.get("canceled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if cancelled {
            return;
        }

        match tag {
            "_backup_export_local" => {
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    let raw_name = val
                        .get("snapshotName")
                        .or_else(|| val.get("filePath"))
                        .and_then(Value::as_str)
                        .map(extract_file_basename)
                        .unwrap_or(".t3kpack");
                    let bytes = val
                        .get("bytesTransferred")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let msg = if bytes > 0 {
                        i18n::tr_zh_fmt_str(
                            "本地备份包已导出：{{name}}（{{size}}）",
                            &[
                                ("name", raw_name),
                                ("size", &format_bytes_human(bytes)),
                            ],
                        )
                    } else {
                        i18n::tr_zh_fmt_str("本地备份包已导出：{{name}}", &[("name", raw_name)])
                    };
                    self.toast_text = Some((msg, false));
                } else {
                    let err = val
                        .get("error")
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| i18n::tr_zh_str("导出本地备份包失败"));
                    self.toast_text = Some((err, true));
                }
            }
            "_backup_inspect_local" => {
                let requires_pass = val
                    .get("requiresPassphrase")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                let file_path = val
                    .get("filePath")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);

                if requires_pass {
                    let was_prompting_same = self.backup_page.backup_local_requires_passphrase
                        && self.backup_page.backup_local_inspect_path.as_deref() == file_path.as_deref();
                    if let Some(p) = file_path {
                        self.backup_page.backup_local_inspect_path = Some(p);
                    }
                    self.backup_page.backup_local_requires_passphrase = true;
                    self.backup_page.backup_local_inspect_summary = val.get("summary").cloned();
                    if was_prompting_same {
                        let err = val
                            .get("error")
                            .and_then(Value::as_str)
                            .map(friendly_backend_error)
                            .unwrap_or_else(|| i18n::tr_zh_str("解密口令校验失败，请重新输入"));
                        self.toast_text = Some((err, true));
                    } else {
                        self.toast_text = Some((
                            i18n::tr_zh_str("已选中加密备份包，请输入解密口令后预览内容"),
                            false,
                        ));
                    }
                } else if ok {
                    if let Some(p) = file_path {
                        self.backup_page.backup_local_inspect_path = Some(p);
                    }
                    self.backup_page.backup_local_requires_passphrase = false;
                    self.backup_page.backup_local_inspect_summary = val.get("summary").cloned();
                    self.toast_text = Some((
                        i18n::tr_zh_str("备份包核验通过，请确认上方勾选范围后点击还原"),
                        false,
                    ));
                } else {
                    let err = val
                        .get("error")
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| i18n::tr_zh_str("读取本地备份包失败"));
                    self.toast_text = Some((err, true));
                }
            }
            "_backup_import_local" => {
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    let scripts = val
                        .get("restoredGestureScripts")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let todos = val
                        .get("restoredTodoTasks")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let clips = val
                        .get("restoredClipboardItems")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let msg = i18n::tr_zh_fmt_str(
                        "备份包还原完成（脚本 {{scripts}} / 待办 {{todos}} / 剪贴板 {{clips}}），已自动留存恢复前保险备份",
                        &[
                            ("scripts", &scripts.to_string()),
                            ("todos", &todos.to_string()),
                            ("clips", &clips.to_string()),
                        ],
                    );
                    self.toast_text = Some((msg, false));
                    self.backup_page.backup_local_inspect_path = None;
                    self.backup_page.backup_local_inspect_summary = None;
                    self.backup_page.backup_local_requires_passphrase = false;
                    if let Some(inp) = self.try_lazy_input(LazyInputSlot::BackupRestorePass).cloned() {
                        inp.update(cx, |st, cx| st.set_value("", window, cx));
                    }
                    self.fetch_domain_for_page("backup", cx);
                    self.fetch_domain_for_page("general", cx);
                } else {
                    let err = val
                        .get("error")
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| i18n::tr_zh_str("导入还原本地备份包失败"));
                    self.toast_text = Some((err, true));
                }
            }
            "_backup_now_done" | "_backup_sync_done" => {
                self.handle_backup_sync_action(tag, val, cx);
            }
            _ => {}
        }
    }

    pub(super) fn render_cloud_backup_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let providers: [(&str, String); 3] = [
            ("folder", i18n::tr_zh_str("同步盘文件夹")),
            ("webdav", i18n::tr_zh_str("WebDAV 网盘")),
            ("s3", "S3 / R2 / OSS".to_string()),
        ];

        let meta_settings = self.backup_settings_cached();
        let has_webdav_pass = meta_settings
            .and_then(|s| s.get("hasWebdavPassword"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let has_s3_secret = meta_settings
            .and_then(|s| s.get("hasS3SecretKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let has_enc_pass = meta_settings
            .and_then(|s| s.get("hasEncryptionPassphrase"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let last_backup_at = meta_settings
            .and_then(|s| s.get("lastBackupAtIso"))
            .and_then(Value::as_str)
            .map(format_utc_iso_or_http_to_local)
            .unwrap_or_default();

        let status_subtitle = if let Some(st) = &self.backup_page.backup_last_status {
            st.clone()
        } else if !last_backup_at.is_empty() {
            i18n::tr_zh_fmt_str(
                "最近备份时间：{{last_backup_at}} · 支持同步盘 / WebDAV / S3 端到端 AES-256-GCM 加密",
                &[("last_backup_at", &last_backup_at)],
            )
        } else {
            i18n::tr_zh_str("统一管理本地 .t3kpack 备份包与三通道加密云同步，支持按作用域精细选择")
        };

        let saved_secret_badge = |show: bool| {
            div().when(show, |el| {
                el.child(status_pill(pal.success, i18n::tr_zh_str("已加密保存，留空保持"), pal))
            })
        };

        let has_encrypted_snapshot = self.backup_page.backup_snapshots.iter().any(|snap| {
            let fname = snap
                .get("fileName")
                .or_else(|| snap.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            snap.get("encrypted")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| is_encrypted_snapshot_filename(fname))
        });

        let scope_section = self.render_backup_scope_section(pal, cx);
        let local_pack_section = self.render_local_pack_section(pal, has_enc_pass, cx);

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(14.0))
            // ── 卡片顶栏 ───────────────────────────────────────────────────────
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::tr_zh_str("数据备份、云同步与本地迁移 (.t3kpack)")),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(status_subtitle),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("启用云备份")),
                            )
                            .child(
                                Switch::new("bak-master-en")
                                    .checked(self.backup_page.backup_enabled)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.backup_page.backup_enabled = *checked;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // ── 区块 A：统一数据作用域面板（云端 & 本地 SSOT） ───────────────────
            .child(scope_section)
            // ── 区块 B：本地单文件 .t3kpack 导入导出快捷条与核验预览卡 ───────────
            .child(local_pack_section)
            .child(flat_divider(pal))
            // ── 区块 C：三通道云端同步与加密快照 ────────────────────────────────
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("cloud", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("三通道云端同步与自动快照")),
                            ),
                    )
                    .child(status_pill(
                        if self.backup_page.backup_enabled {
                            pal.success
                        } else {
                            pal.text_muted
                        },
                        if self.backup_page.backup_enabled {
                            i18n::tr_zh_str("云端同步已开启")
                        } else {
                            i18n::tr_zh_str("未启用云端同步")
                        },
                        pal,
                    )),
            )
            // 三通道分段切换条
            .child(
                segmented_track(pal)
                    .w_full()
                    .flex_wrap()
                    .children(providers.into_iter().map(|(pid, lbl)| {
                        let active = self.backup_page.backup_provider == pid;
                        let next_p = pid.to_string();
                        segmented_item(
                            SharedString::from(format!("bak-prov-{pid}")),
                            lbl,
                            active,
                            26.0,
                            pal,
                        )
                        .flex_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.backup_page.backup_provider = next_p.clone();
                            cx.notify();
                        }))
                    })),
            )
            // 通道表单主体
            .child(match self.backup_page.backup_provider.as_str() {
                "folder" => v_flex()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        crate::ui_primitives::t3k_input(
                                            self.lazy_input(super::LazyInputSlot::BackupFolder),
                                            BTN_H_STANDARD,
                                        )
                                        .cleanable(true),
                                    ),
                            )
                            .child(
                                std_button("bak-browse-dir", i18n::tr_zh_str("选择目录..."), BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("folder-open"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text =
                                                Some((i18n::tr_zh_str("独立预览模式无法打开目录选择器"), true));
                                            cx.notify();
                                            return;
                                        }
                                        let q = this.pending_action_results.clone();
                                        let dirty = this.async_dirty.clone();
                                        call_rpc("settings", "backup.browseDirectory", json!({}), move |v| {
                                            if let Ok(mut g) = q.lock() {
                                                g.push(("_backup_browse_folder".to_string(), v));
                                            }
                                            dirty.store(true, Ordering::Release);
                                        });
                                    })),
                            )
                            .child(
                                std_button("bak-open-local", i18n::tr_zh_str("打开目录"), BTN_H_STANDARD)
                                    .ghost()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let dir = this
                                            .lazy_input(super::LazyInputSlot::BackupFolder)
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if dir.is_empty() {
                                            this.toast_text =
                                                Some((i18n::tr_zh_str("请先选择或填写本地同步盘目录"), true));
                                            cx.notify();
                                            return;
                                        }
                                        this.invoke_host_action(
                                            "system.openFolder",
                                            json!({ "path": dir }),
                                            i18n::tr_zh_str("已打开本地备份文件夹"),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .when(!self.backup_page.backup_detected_folders.is_empty(), |col| {
                        col.child(
                            h_dir()
                                .gap(px(6.0))
                                .flex_wrap()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("自动探测到的同步盘：")),
                                )
                                .children(self.backup_page.backup_detected_folders.iter().enumerate().map(|(idx, f)| {
                                    let name = f
                                        .get("label")
                                        .or_else(|| f.get("name"))
                                        .and_then(Value::as_str)
                                        .map(str::to_string)
                                        .unwrap_or_else(|| i18n::tr_zh_str("同步盘"));
                                    let path = f.get("path").and_then(Value::as_str).unwrap_or("").to_string();
                                    std_button(
                                        SharedString::from(format!("bak-det-{idx}")),
                                        name,
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let p = path.clone();
                                        this.lazy_input(super::LazyInputSlot::BackupFolder)
                                            .update(cx, |st, cx| st.set_value(p, window, cx));
                                        cx.notify();
                                    }))
                                })),
                        )
                    })
                    .into_any_element(),
                "webdav" => v_flex()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("WebDAV 服务器地址 (URL)")),
                            )
                            .child(t3k_input(self.lazy_input(super::LazyInputSlot::BackupWebdavUrl), BTN_H_STANDARD).cleanable(true)),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("用户名")),
                                    )
                                    .child(t3k_input(self.lazy_input(super::LazyInputSlot::BackupWebdavUser), BTN_H_STANDARD).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("应用专用凭证")),
                                            )
                                            .child(saved_secret_badge(has_webdav_pass)),
                                    )
                                    .child(
                                        t3k_input(self.lazy_input(super::LazyInputSlot::BackupWebdavPass), BTN_H_STANDARD)
                                            .cleanable(true)
                                            .mask_toggle(),
                                    ),
                            ),
                    )
                    .into_any_element(),
                _ => v_flex()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("Endpoint 端点地址")),
                                    )
                                    .child(t3k_input(self.lazy_input(super::LazyInputSlot::BackupS3Endpoint), BTN_H_STANDARD).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .w(if is_narrow { px(260.0) } else { px(180.0) })
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("Region 区域")),
                                    )
                                    .child(t3k_input(self.lazy_input(super::LazyInputSlot::BackupS3Region), BTN_H_STANDARD).cleanable(true)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("Bucket 存储桶")),
                                    )
                                    .child(t3k_input(self.lazy_input(super::LazyInputSlot::BackupS3Bucket), BTN_H_STANDARD).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("Prefix 对象前缀")),
                                    )
                                    .child(t3k_input(self.lazy_input(super::LazyInputSlot::BackupS3Prefix), BTN_H_STANDARD).cleanable(true)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("Access Key ID"),
                                    )
                                    .child(t3k_input(self.lazy_input(super::LazyInputSlot::BackupS3Ak), BTN_H_STANDARD).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child("Secret Access Key"),
                                            )
                                            .child(saved_secret_badge(has_s3_secret)),
                                    )
                                    .child(
                                        t3k_input(self.lazy_input(super::LazyInputSlot::BackupS3Sk), BTN_H_STANDARD)
                                            .cleanable(true)
                                            .mask_toggle(),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("使用 Path-Style 路径寻址（MinIO / 自建对象存储建议开启）")),
                            )
                            .child(
                                Switch::new("bak-s3-pathstyle")
                                    .checked(self.backup_page.backup_s3_path_style)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.backup_page.backup_s3_path_style = *checked;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element(),
            })
            // 端到端加密、保留份数 (keepCount 1..100) 与退出自动备份
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(lucide_svg("archive", 14.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("快照保留份数")),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("超出自动滚动清理最旧快照 (1–100)")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(
                                        std_button("bak-keep-dec", "-", BTN_H_COMPACT)
                                            .outline()
                                            .disabled(self.backup_page.backup_keep_count <= 1)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.backup_page.backup_keep_count = (this.backup_page.backup_keep_count - 1).clamp(1, 100);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .min_w(px(56.0))
                                            .h(crate::typography::spx(BTN_H_COMPACT))
                                            .px(crate::typography::spx(8.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .tabular_nums()
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_fmt_str(
                                                "{{v1}} 份",
                                                &[("v1", &self.backup_page.backup_keep_count.clamp(1, 100).to_string())],
                                            )),
                                    )
                                    .child(
                                        std_button("bak-keep-inc", "+", BTN_H_COMPACT)
                                            .outline()
                                            .disabled(self.backup_page.backup_keep_count >= 100)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.backup_page.backup_keep_count = (this.backup_page.backup_keep_count + 1).clamp(1, 100);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("shield", 14.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("AES-256-GCM 端到端加密备份")),
                                    )
                                    .child(saved_secret_badge(
                                        (self.backup_page.backup_encrypt || self.backup_page.backup_local_export_encrypt) && has_enc_pass,
                                    )),
                            )
                            .child(
                                h_dir()
                                    .gap(px(14.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("退出自动备份")),
                                            )
                                            .child(
                                                Switch::new("bak-auto-exit")
                                                    .checked(self.backup_page.backup_auto_on_exit)
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        this.backup_page.backup_auto_on_exit = *checked;
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("启用加密")),
                                            )
                                            .child(
                                                Switch::new("bak-encrypt-sw")
                                                    .checked(self.backup_page.backup_encrypt)
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        this.backup_page.backup_encrypt = *checked;
                                                        cx.notify();
                                                    })),
                                            ),
                                    ),
                            ),
                    )
                    .when(!self.backup_page.backup_encrypt && has_encrypted_snapshot, |col| {
                        col.child(notice_banner(
                            "lock",
                            pal.warning,
                            i18n::tr_zh_str("恢复历史加密快照仍需验证口令"),
                            i18n::tr_zh_str("当前已关闭新备份的端到端加密开关，但云端存在历史 AES-256 加密快照；恢复时请在下方填写当时设置的解密口令（若本机已缓存口令可留空）。"),
                            pal,
                        ))
                    })
                    .when(
                        self.backup_page.backup_encrypt || self.backup_page.backup_local_export_encrypt || has_encrypted_snapshot,
                        |col| {
                            col.child(
                                v_flex()
                                    .gap(px(4.0))
                                    .when(!self.backup_page.backup_encrypt && has_encrypted_snapshot, |inner| {
                                        inner.child(
                                            h_dir()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh_str("历史加密快照解密口令")),
                                                )
                                                .child(saved_secret_badge(has_enc_pass)),
                                        )
                                    })
                                    .child(
                                        t3k_input(self.lazy_input(super::LazyInputSlot::BackupPassphrase), BTN_H_STANDARD)
                                            .cleanable(true)
                                            .mask_toggle(),
                                    ),
                            )
                        },
                    ),
            )
            // 同步状态摘要与冲突裁决条（无重复操作按钮）
            .child(self.render_manual_sync_bar(pal, cx))
            // 统一单排 4 枚语义清晰操作按钮（保存配置 / 测试连接 / 立即上传备份 / 从云端恢复）
            .child(
                h_dir()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(
                        std_button("bak-save-btn", i18n::t_or("", "保存配置", "Save Settings"), BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("check"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let payload = this.build_backup_payload(cx);
                                this.invoke_host_action_and_refresh(
                                    "backup.saveSettings",
                                    payload,
                                    i18n::tr_zh_str("云端备份配置已保存"),
                                    "backup",
                                    cx,
                                );
                                this.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
                            })),
                    )
                    .child(
                        std_button("bak-test-btn", i18n::tr_zh_str("测试连接"), BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("globe"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let payload = this.build_backup_payload(cx);
                                this.invoke_host_action(
                                    "backup.testConnection",
                                    payload,
                                    i18n::tr_zh_str("云端备份通道连接测试成功"),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("bak-run-now-btn", i18n::t_or("", "立即上传备份", "Upload Backup"), BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("upload"))
                            .disabled(self.backup_page.backup_sync_busy || !self.has_any_backup_scope_selected())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.trigger_backup_now(window, cx);
                            })),
                    )
                    .child(
                        std_button("bak-list-snaps", i18n::t_or("", "从云端恢复", "Restore from Cloud"), BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("download"))
                            .disabled(self.backup_page.backup_sync_busy || !self.has_any_backup_scope_selected())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let payload = this.build_backup_payload(cx);
                                this.fetch_rpc_into("_backup_snapshots", "backup.listSnapshots", payload, cx);
                                this.toast_text =
                                    Some((i18n::tr_zh_str("正在拉取远端配置快照列表..."), false));
                                cx.notify();
                            })),
                    ),
            )
            // 已拉取的云端快照列表（兼容 .t3kpack / .enc.t3kpack / .t3kbak / .enc.t3kbak，恢复透传当前 scope）
            .when(!self.backup_page.backup_snapshots.is_empty(), |col| {
                col.child(
                    v_flex()
                        .pt(px(4.0))
                        .child(flat_divider(pal))
                        .child(
                            h_dir()
                                .w_full()
                                .py(px(8.0))
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_fmt_str(
                                            "可用云端快照 ({{count}})",
                                            &[("count", &self.backup_page.backup_snapshots.len().to_string())],
                                        )),
                                )
                                .child(
                                    std_button(
                                        "bak-pull-latest-btn",
                                        i18n::t_or("", "一键合并最新", "Merge Latest"),
                                        BTN_H_COMPACT,
                                    )
                                    .ghost()
                                    .icon(t3k_btn_icon("download"))
                                    .disabled(self.backup_page.backup_sync_busy || !self.has_any_backup_scope_selected())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.trigger_manual_sync("pull_latest", window, cx);
                                    })),
                                ),
                        )
                        .children(self.backup_page.backup_snapshots.iter().enumerate().map(|(i, snap)| {
                            let sid = snap
                                .get("id")
                                .or_else(|| snap.get("snapshotId"))
                                .or_else(|| snap.get("fileName"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let file_name = snap
                                .get("fileName")
                                .or_else(|| snap.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or(&sid)
                                .to_string();
                            let mod_time = snap
                                .get("modifiedAtIso")
                                .or_else(|| snap.get("createdAt"))
                                .and_then(Value::as_str)
                                .map(format_utc_iso_or_http_to_local)
                                .unwrap_or_default();
                            let size_bytes = snap
                                .get("sizeBytes")
                                .or_else(|| snap.get("size"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            let encrypted = snap
                                .get("encrypted")
                                .and_then(Value::as_bool)
                                .unwrap_or_else(|| is_encrypted_snapshot_filename(&file_name));
                            let fmt_badge = snapshot_format_badge(&file_name);

                            let title = if !mod_time.is_empty() && !file_name.is_empty() && file_name != mod_time {
                                format!("{} · {}", ltr_isolate(&file_name), ltr_isolate(&mod_time))
                            } else if !file_name.is_empty() {
                                ltr_isolate(&file_name).to_string()
                            } else {
                                ltr_isolate(&mod_time).to_string()
                            };
                            let sid_btn = sid.clone();
                            let title_cfm = title.clone();

                            h_dir()
                                .min_h(px(38.0))
                                .px(px(6.0))
                                .py(px(4.0))
                                .rounded(px(R_CONTROL))
                                .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(lucide_svg("archive", 14.0).flex_shrink_0().text_color(pal.text_muted))
                                        .child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!("bak-snap-title-{i}")),
                                                title,
                                                crate::typography::TYPE_CAPTION,
                                                FontWeight::MEDIUM,
                                                pal.text_primary,
                                            )
                                            .flex_1(),
                                        )
                                        .when_some(fmt_badge, |r, badge| {
                                            r.child(status_pill(pal.text_secondary, badge, pal))
                                        })
                                        .when(encrypted, |r| r.child(status_pill(pal.accent, "AES-256", pal)))
                                        .when(size_bytes > 0, |r| {
                                            r.child(status_pill(pal.text_muted, format_bytes_human(size_bytes), pal))
                                        }),
                                )
                                .child(
                                    std_button(
                                        SharedString::from(format!("bak-restore-{i}")),
                                        i18n::tr_zh_str("恢复此快照"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.has_any_backup_scope_selected() {
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("请至少勾选一项要备份或导出的数据模块"),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let pass = this
                                            .lazy_input(super::LazyInputSlot::BackupPassphrase)
                                            .read(cx)
                                            .value()
                                            .to_string();
                                        let scope_json = this.build_backup_scope_json();
                                        let enc_note = if encrypted && pass.is_empty() && !has_enc_pass {
                                            i18n::tr_zh_str("（该快照为 AES-256 加密快照，如尚未输入解密口令请先填写后再恢复）")
                                        } else {
                                            String::new()
                                        };
                                        this.open_confirm_modal(
                                            i18n::tr_zh_str("确认恢复云端配置快照"),
                                            i18n::tr_zh_fmt_str(
                                                "将按上方勾选的数据范围使用快照「{{title_cfm}}」还原至本机（覆盖前自动留存防误删备份），是否继续？{{enc_note}}",
                                                &[
                                                    ("title_cfm", &title_cfm),
                                                    ("enc_note", &enc_note),
                                                ],
                                            ),
                                            i18n::tr_zh_str("确认覆盖恢复"),
                                            true,
                                            "backup.restoreSnapshot",
                                            json!({
                                                "snapshotId": sid_btn,
                                                "passphrase": pass,
                                                "scope": scope_json,
                                            }),
                                            i18n::tr_zh_str("已从云端快照恢复配置"),
                                            "backup",
                                            cx,
                                        );
                                    })),
                                )
                        })),
                )
            })
    }

    /// 区块 A：统一备份与导出作用域面板（云端自动同步与本地导入导出单一事实源）
    fn render_backup_scope_section(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> Div {
        let selected_count = self.selected_scope_module_count();
        let any_scope = self.has_any_backup_scope_selected();
        let clip_no_subtype = self.backup_page.backup_scope_clipboard && !self.has_any_clipboard_subtype_selected();

        let render_scope_tile = |id: &'static str,
                                 icon: &'static str,
                                 label: String,
                                 active: bool,
                                 cx: &mut Context<Self>,
                                 on_toggle: fn(&mut Self, &mut Context<Self>)| {
            let mut tile = h_dir()
                .id(SharedString::from(id))
                .min_h(px(34.0))
                .px(px(11.0))
                .py(px(6.0))
                .rounded(px(R_CONTROL))
                .gap(px(7.0))
                .items_center()
                .cursor_pointer()
                .bg(if active { pal.surface_bg } else { pal.control_track })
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
                    })
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    on_toggle(this, cx);
                }));

            tile = tile
                .child(
                    div()
                        .size(px(15.0))
                        .flex_shrink_0()
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(if active { pal.accent } else { pal.border_strong })
                        .bg(if active { pal.accent } else { pal.surface_bg })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(active, |b| b.child(lucide_svg("check", 10.5).text_color(pal.on_accent))),
                )
                .child(
                    lucide_svg(icon, 13.5)
                        .flex_shrink_0()
                        .text_color(if active { pal.accent_text } else { pal.text_muted }),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_start_dir()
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
                        .child(label),
                );
            tile
        };

        let tile_settings = render_scope_tile(
            "bak-scope-settings",
            "settings",
            i18n::tr_zh_str("基础设置（通用偏好、快捷键、手势、动作流、超级面板、文本扩展短语、翻译生词本与 WindowKit）"),
            self.backup_page.backup_scope_settings,
            cx,
            |this, cx| {
                this.backup_page.backup_scope_settings = !this.backup_page.backup_scope_settings;
                cx.notify();
            },
        );
        let tile_lua = render_scope_tile(
            "bak-scope-lua",
            "code",
            i18n::tr_zh_str("自定义手势 Lua 脚本"),
            self.backup_page.backup_scope_gesture_scripts,
            cx,
            |this, cx| {
                this.backup_page.backup_scope_gesture_scripts = !this.backup_page.backup_scope_gesture_scripts;
                cx.notify();
            },
        );
        let tile_todo = render_scope_tile(
            "bak-scope-todo",
            "square-check",
            i18n::tr_zh_str("待办清单 (To Do)"),
            self.backup_page.backup_scope_todo,
            cx,
            |this, cx| {
                this.backup_page.backup_scope_todo = !this.backup_page.backup_scope_todo;
                cx.notify();
            },
        );
        let tile_clipboard = render_scope_tile(
            "bak-scope-clipboard",
            "clipboard-list",
            i18n::tr_zh_str("历史剪贴板"),
            self.backup_page.backup_scope_clipboard,
            cx,
            |this, cx| {
                this.backup_page.backup_scope_clipboard = !this.backup_page.backup_scope_clipboard;
                cx.notify();
            },
        );

        v_flex()
            .w_full()
            .p(px(12.0))
            .rounded(px(R_CARD))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .gap(px(10.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(6.5))
                                    .items_center()
                                    .child(lucide_svg("layers", 14.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("备份与导出包含的数据")),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str(
                                        "云端自动同步与本地导入/导出共用以下勾选范围（兼容旧版 .t3kbak 与 config.json）",
                                    )),
                            ),
                    )
                    .child(status_pill(
                        if any_scope { pal.accent } else { pal.warning },
                        i18n::tr_zh_fmt_str(
                            "已选 {{count}}/4 项",
                            &[("count", &selected_count.to_string())],
                        ),
                        pal,
                    )),
            )
            // 4 个核心作用域勾选胶囊
            .child(
                h_dir()
                    .w_full()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(tile_settings)
                    .child(tile_lua)
                    .child(tile_todo)
                    .child(tile_clipboard),
            )
            // 剪贴板分类型细粒度子面板
            .when(self.backup_page.backup_scope_clipboard, |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .gap(px(9.0))
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            lucide_svg("sliders-horizontal", 13.0)
                                                .text_color(pal.text_secondary),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh_str("剪贴板分类型同步策略")),
                                        ),
                                )
                                .child(status_pill(
                                    pal.text_muted,
                                    i18n::tr_zh_fmt_str(
                                        "最多同步最近 {{count}} 条",
                                        &[("count", &self.backup_page.backup_scope_clip_max_items.clamp(10, 5000).to_string())],
                                    ),
                                    pal,
                                )),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(
                                    selectable_chip(
                                        "bak-clip-text",
                                        i18n::tr_zh_str("纯文本与富文本"),
                                        self.backup_page.backup_scope_clip_text,
                                        pal,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.backup_page.backup_scope_clip_text = !this.backup_page.backup_scope_clip_text;
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    selectable_chip(
                                        "bak-clip-color",
                                        i18n::tr_zh_str("颜色条目"),
                                        self.backup_page.backup_scope_clip_color,
                                        pal,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.backup_page.backup_scope_clip_color = !this.backup_page.backup_scope_clip_color;
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    selectable_chip(
                                        "bak-clip-image",
                                        i18n::tr_zh_str("图片媒体"),
                                        self.backup_page.backup_scope_clip_image,
                                        pal,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.backup_page.backup_scope_clip_image = !this.backup_page.backup_scope_clip_image;
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    selectable_chip(
                                        "bak-clip-file",
                                        i18n::tr_zh_str("文件路径引用（仅路径）"),
                                        self.backup_page.backup_scope_clip_file,
                                        pal,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.backup_page.backup_scope_clip_file = !this.backup_page.backup_scope_clip_file;
                                        cx.notify();
                                    })),
                                ),
                        )
                        .when(clip_no_subtype, |inner| {
                            inner.child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("circle-alert", 13.0).text_color(pal.warning))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.warning)
                                            .child(i18n::tr_zh_str("请至少勾选一种剪贴板条目类型，否则将跳过历史剪贴板")),
                                    ),
                            )
                        })
                        .when(self.backup_page.backup_scope_clip_image, |inner| {
                            inner
                                .child(flat_divider(pal))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(10.0))
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh_str("单张图片上限")),
                                                )
                                                .child(
                                                    segmented_track(pal).children(
                                                        CLIP_MAX_IMAGE_KB_PRESETS.iter().map(|&(kb, lbl)| {
                                                            let active = self.backup_page.backup_scope_clip_max_img_kb == kb;
                                                            segmented_item(
                                                                SharedString::from(format!("bak-clip-imgkb-{kb}")),
                                                                lbl,
                                                                active,
                                                                24.0,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.backup_page.backup_scope_clip_max_img_kb = kb;
                                                                cx.notify();
                                                            }))
                                                        }),
                                                    ),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh_str("图片总量上限")),
                                                )
                                                .child(
                                                    segmented_track(pal).children(
                                                        CLIP_MAX_TOTAL_MB_PRESETS.iter().map(|&(mb, lbl)| {
                                                            let active = self.backup_page.backup_scope_clip_max_total_mb == mb;
                                                            segmented_item(
                                                                SharedString::from(format!("bak-clip-totmb-{mb}")),
                                                                lbl,
                                                                active,
                                                                24.0,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.backup_page.backup_scope_clip_max_total_mb = mb;
                                                                cx.notify();
                                                            }))
                                                        }),
                                                    ),
                                                ),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(lucide_svg("info", 13.0).text_color(pal.text_muted))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str(
                                                    "超出单张或总上限的图片将自动跳过，防止拖慢云盘同步与占用过多空间",
                                                )),
                                        ),
                                )
                        }),
                )
            })
            .when(!any_scope, |col| {
                col.child(
                    h_dir()
                        .gap(px(6.0))
                        .items_center()
                        .child(lucide_svg("circle-alert", 13.5).text_color(pal.warning))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.warning)
                                .child(i18n::tr_zh_str("请至少勾选一项要备份或导出的数据模块")),
                        ),
                )
            })
            .child(self.render_sync_compat_and_secrets_row(pal, cx))
    }

    /// 统一处理拖入本地 `.t3kpack` / `.enc.t3kpack` / `.t3kbak` 备份包（原生 OLE on_drop 与管理员 UIPI 穿透桥共享 SSOT）
    pub(in crate::views::settings_view) fn handle_backup_dropped_package_path(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            self.toast_text = Some((i18n::tr_zh_str("独立预览模式无法解析本地备份包"), true));
            cx.notify();
            return;
        }
        let path_str = path.to_string_lossy().to_string();
        if path_str.trim().is_empty() {
            return;
        }
        if let Some(inp) = self.try_lazy_input(LazyInputSlot::BackupRestorePass).cloned() {
            inp.update(cx, |st, cx| st.set_value("", window, cx));
        }
        self.ui_flags.insert("gen_simple_open_backup".into(), true);
        self.backup_page.backup_local_busy = true;
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| i18n::tr_zh_str("备份包"));
        self.toast_text = Some((
            i18n::tr_zh_fmt_str("正在核验本地备份包：{{name}}...", &[("name", fname.as_str())]),
            false,
        ));
        let q = self.pending_action_results.clone();
        let dirty = self.async_dirty.clone();
        call_rpc(
            "settings",
            "backup.inspectLocalFile",
            json!({ "path": path_str }),
            move |v| {
                if let Ok(mut g) = q.lock() {
                    g.push(("_backup_inspect_local".to_string(), v));
                }
                dirty.store(true, Ordering::Release);
            },
        );
        cx.notify();
    }

    /// 区块 B：本地单文件 .t3kpack 导入导出快捷条 + 就地核验与选择性还原内联卡片
    fn render_local_pack_section(
        &self,
        pal: GpuiPalette,
        has_enc_pass: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let any_scope = self.has_any_backup_scope_selected();
        let preview_card = self
            .backup_page.backup_local_inspect_path
            .as_ref()
            .map(|p| self.render_local_inspect_card(p, pal, has_enc_pass, cx));

        v_flex()
            .id("bak-local-pack-dropzone")
            .w_full()
            .p(px(12.0))
            .rounded(px(R_CARD))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .gap(px(10.0))
            .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, window, cx| {
                if let Some(pkg) = paths.paths().iter().find(|p| {
                    let lower = p.to_string_lossy().to_ascii_lowercase();
                    lower.ends_with(".t3kpack") || lower.ends_with(".t3kbak")
                }) {
                    this.handle_backup_dropped_package_path(pkg, window, cx);
                }
            }))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(6.5))
                            .items_center()
                            .child(lucide_svg("hard-drive", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("本地备份包 (.t3kpack)")),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("使用加密口令导出")),
                            )
                            .child(
                                Switch::new("bak-local-export-enc")
                                    .checked(self.backup_page.backup_local_export_encrypt)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.backup_page.backup_local_export_encrypt = *checked;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                h_dir()
                    .w_full()
                    .flex_wrap()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        std_button(
                            "bak-export-local",
                            i18n::tr_zh_str("导出为本地备份包 (.t3kpack)"),
                            BTN_H_STANDARD,
                        )
                        .primary()
                        .icon(t3k_btn_icon("download"))
                        .disabled(self.backup_page.backup_local_busy || !any_scope)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !is_ipc_connected() {
                                this.toast_text = Some((
                                    i18n::tr_zh_str("独立预览模式无法导出本地备份包"),
                                    true,
                                ));
                                cx.notify();
                                return;
                            }
                            if !this.has_any_backup_scope_selected() {
                                this.toast_text = Some((
                                    i18n::tr_zh_str("请至少勾选一项要备份或导出的数据模块"),
                                    true,
                                ));
                                cx.notify();
                                return;
                            }
                            let pass = if this.backup_page.backup_local_export_encrypt {
                                let p = this
                                    .lazy_input_value(LazyInputSlot::BackupPassphrase, cx)
                                    .trim()
                                    .to_string();
                                if p.is_empty() && !has_enc_pass {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("请先在下方填写 AES-256-GCM 加密口令后再导出加密包"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                p
                            } else {
                                String::new()
                            };
                            this.backup_page.backup_local_busy = true;
                            this.toast_text = Some((i18n::tr_zh_str("正在生成本地备份包..."), false));
                            let q = this.pending_action_results.clone();
                            let dirty = this.async_dirty.clone();
                            let payload = json!({
                                "scope": this.build_backup_scope_json(),
                                "encrypt": this.backup_page.backup_local_export_encrypt,
                                "passphrase": pass,
                            });
                            call_rpc("settings", "backup.exportLocalPackage", payload, move |v| {
                                if let Ok(mut g) = q.lock() {
                                    g.push(("_backup_export_local".to_string(), v));
                                }
                                dirty.store(true, Ordering::Release);
                            });
                            cx.notify();
                        })),
                    )
                    .child(
                        std_button(
                            "bak-import-local",
                            i18n::tr_zh_str("导入并还原备份包..."),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .icon(t3k_btn_icon("folder-open"))
                        .disabled(self.backup_page.backup_local_busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if !is_ipc_connected() {
                                this.toast_text = Some((
                                    i18n::tr_zh_str("独立预览模式无法导入本地备份包"),
                                    true,
                                ));
                                cx.notify();
                                return;
                            }
                            if let Some(inp) = this.try_lazy_input(LazyInputSlot::BackupRestorePass).cloned() {
                                inp.update(cx, |st, cx| st.set_value("", window, cx));
                            }
                            this.backup_page.backup_local_busy = true;
                            let q = this.pending_action_results.clone();
                            let dirty = this.async_dirty.clone();
                            call_rpc("settings", "backup.inspectLocalFile", json!({ "path": "" }), move |v| {
                                if let Ok(mut g) = q.lock() {
                                    g.push(("_backup_inspect_local".to_string(), v));
                                }
                                dirty.store(true, Ordering::Release);
                            });
                            cx.notify();
                        })),
                    ),
            )
            .when(self.backup_page.backup_local_export_encrypt && !has_enc_pass, |col| {
                col.child(
                    h_dir()
                        .gap(px(6.0))
                        .items_center()
                        .child(lucide_svg("lock", 13.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_str(
                                    "加密导出将使用下方 AES-256-GCM 端到端加密口令（生成 .enc.t3kpack 文件）",
                                )),
                        ),
                )
            })
            .when_some(preview_card, |col, card| col.child(card))
    }

    /// 本地备份包核验与选择性还原内联预览卡片
    fn render_local_inspect_card(
        &self,
        inspect_path: &str,
        pal: GpuiPalette,
        has_enc_pass: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let base_name = extract_file_basename(inspect_path).to_string();
        let path_for_unlock = inspect_path.to_string();
        let path_for_import = inspect_path.to_string();
        let summary = self.backup_page.backup_local_inspect_summary.as_ref();

        let is_encrypted = self.backup_page.backup_local_requires_passphrase
            || summary
                .and_then(|s| s.get("encrypted"))
                .and_then(Value::as_bool)
                .unwrap_or_else(|| is_encrypted_snapshot_filename(&base_name));
        let schema_ver = summary
            .and_then(|s| s.get("schemaVersion"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let app_ver = summary
            .and_then(|s| s.get("appVersion"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let exported_at = summary
            .and_then(|s| s.get("exportedAt"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(format_utc_iso_or_http_to_local)
            .unwrap_or_default();
        let machine_name = summary
            .and_then(|s| s.get("machineName"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();

        let has_settings = summary
            .and_then(|s| s.get("hasSettings"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let workflow_count = summary
            .and_then(|s| s.get("workflowCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let te_rule_count = summary
            .and_then(|s| s.get("textExpanderRuleCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let translate_total_count = summary
            .and_then(|s| s.get("translateHistoryCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .saturating_add(
                summary
                    .and_then(|s| s.get("translateVocabCount"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            );
        let gesture_scripts = summary
            .and_then(|s| s.get("gestureScriptCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let has_todo = summary
            .and_then(|s| s.get("hasTodo"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let todo_tasks = summary
            .and_then(|s| s.get("todoTaskCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let todo_lists = summary
            .and_then(|s| s.get("todoListCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let has_clipboard = summary
            .and_then(|s| s.get("hasClipboard"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let clip_counts = summary.and_then(|s| s.get("clipboardCounts"));
        let clip_text = clip_counts
            .and_then(|c| c.get("text"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let clip_color = clip_counts
            .and_then(|c| c.get("color"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let clip_image = clip_counts
            .and_then(|c| c.get("image"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let clip_file = clip_counts
            .and_then(|c| c.get("file"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let clip_skipped = clip_counts
            .and_then(|c| c.get("skippedImages"))
            .and_then(Value::as_u64)
            .unwrap_or(0);

        let has_any_content = has_settings
            || workflow_count > 0
            || te_rule_count > 0
            || translate_total_count > 0
            || gesture_scripts > 0
            || has_todo
            || has_clipboard;
        let can_confirm_import = !self.backup_page.backup_local_busy
            && !self.backup_page.backup_local_requires_passphrase
            && self.has_any_backup_scope_selected()
            && has_any_content;

        v_flex()
            .w_full()
            .p(px(12.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.accent_border)
            .gap(px(10.0))
            // 预览卡顶栏
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(7.0))
                            .items_center()
                            .flex_wrap()
                            .child(lucide_svg("file-archive", 14.5).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("备份包内容核验与选择性还原")),
                            )
                            .when(is_encrypted, |r| {
                                r.child(status_pill(pal.accent, "AES-256", pal))
                            })
                            .when(schema_ver >= 2, |r| {
                                r.child(status_pill(pal.success, ".t3kpack v2", pal))
                            })
                            .when(schema_ver == 1, |r| {
                                r.child(status_pill(pal.text_secondary, ".t3kbak v1", pal))
                            }),
                    )
                    .child(
                        std_button("bak-inspect-close", i18n::tr_zh_str("关闭预览"), BTN_H_COMPACT)
                            .ghost()
                            .icon(t3k_btn_icon("x"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.backup_page.backup_local_inspect_path = None;
                                this.backup_page.backup_local_inspect_summary = None;
                                this.backup_page.backup_local_requires_passphrase = false;
                                if let Some(inp) = this.try_lazy_input(LazyInputSlot::BackupRestorePass).cloned() {
                                    inp.update(cx, |st, cx| st.set_value("", window, cx));
                                }
                                cx.notify();
                            })),
                    ),
            )
            // 选中的文件名称行
            .child(
                h_dir()
                    .w_full()
                    .gap(px(6.0))
                    .items_center()
                    .child(lucide_svg("file", 13.0).text_color(pal.text_muted))
                    .child(
                        truncated_text_with_tooltip(
                            "bak-inspect-fname",
                            ltr_isolate(&base_name),
                            crate::typography::TYPE_CAPTION,
                            FontWeight::SEMIBOLD,
                            pal.text_primary,
                        )
                        .flex_1(),
                    ),
            )
            // 分支 1：加密包需要输入解密口令二次解包
            .when(self.backup_page.backup_local_requires_passphrase, |col| {
                col.child(
                    v_flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w_full()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(i18n::tr_zh_str(
                                    "该备份包已启用 AES-256-GCM 加密，请输入解密口令以核验包内数据",
                                )),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .gap(px(8.0))
                                .items_center()
                                .flex_wrap()
                                .child(
                                    div().flex_1().min_w(px(180.0)).child(
                                        t3k_input(self.lazy_input(LazyInputSlot::BackupRestorePass), BTN_H_STANDARD)
                                            .cleanable(true)
                                            .mask_toggle(),
                                    ),
                                )
                                .child(
                                    std_button(
                                        "bak-inspect-unlock",
                                        i18n::tr_zh_str("解密预览"),
                                        BTN_H_STANDARD,
                                    )
                                    .primary()
                                    .icon(t3k_btn_icon("lock-open"))
                                    .disabled(self.backup_page.backup_local_busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let pass = this
                                            .lazy_input_value(LazyInputSlot::BackupRestorePass, cx)
                                            .trim()
                                            .to_string();
                                        if pass.is_empty() {
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("请先输入该加密备份包的解密口令"),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        this.backup_page.backup_local_busy = true;
                                        let q = this.pending_action_results.clone();
                                        let dirty = this.async_dirty.clone();
                                        let payload = json!({
                                            "path": path_for_unlock,
                                            "passphrase": pass,
                                        });
                                        call_rpc("settings", "backup.inspectLocalFile", payload, move |v| {
                                            if let Ok(mut g) = q.lock() {
                                                g.push(("_backup_inspect_local".to_string(), v));
                                            }
                                            dirty.store(true, Ordering::Release);
                                        });
                                        cx.notify();
                                    })),
                                ),
                        ),
                )
            })
            // 分支 2：已解包预览摘要与一键确认还原
            .when(!self.backup_page.backup_local_requires_passphrase, |col| {
                col
                    // 来源设备 / 版本 / 导出时间
                    .when(
                        !machine_name.is_empty() || !app_ver.is_empty() || !exported_at.is_empty(),
                        |inner| {
                            inner.child(
                                h_dir()
                                    .w_full()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .items_center()
                                    .when(!machine_name.is_empty(), |r| {
                                        r.child(status_pill(
                                            pal.text_muted,
                                            i18n::tr_zh_fmt_str(
                                                "来源设备：{{name}}",
                                                &[("name", &ltr_isolate(&machine_name))],
                                            ),
                                            pal,
                                        ))
                                    })
                                    .when(!app_ver.is_empty(), |r| {
                                        r.child(status_pill(
                                            pal.text_muted,
                                            i18n::tr_zh_fmt_str(
                                                "版本：{{ver}}",
                                                &[("ver", &ltr_isolate(&app_ver))],
                                            ),
                                            pal,
                                        ))
                                    })
                                    .when(!exported_at.is_empty(), |r| {
                                        r.child(status_pill(
                                            pal.text_muted,
                                            i18n::tr_zh_fmt_str(
                                                "导出时间：{{time}}",
                                                &[("time", &ltr_isolate(&exported_at))],
                                            ),
                                            pal,
                                        ))
                                    }),
                            )
                        },
                    )
                    // 包内数据内容徽章墙
                    .child(
                        h_dir()
                            .w_full()
                            .flex_wrap()
                            .gap(px(6.0))
                            .items_center()
                            .when(has_settings, |r| {
                                r.child(status_pill(
                                    pal.accent,
                                    i18n::tr_zh_str("配置设置与快捷键"),
                                    pal,
                                ))
                            })
                            .when(workflow_count > 0, |r| {
                                r.child(status_pill(
                                    pal.accent,
                                    i18n::tr_zh_fmt_str("动作流 {{count}} 条", &[("count", &workflow_count.to_string())]),
                                    pal,
                                ))
                            })
                            .when(te_rule_count > 0, |r| {
                                r.child(status_pill(
                                    pal.accent,
                                    i18n::tr_zh_fmt_str("文本短语 {{count}} 条", &[("count", &te_rule_count.to_string())]),
                                    pal,
                                ))
                            })
                            .when(translate_total_count > 0, |r| {
                                r.child(status_pill(
                                    pal.accent,
                                    i18n::tr_zh_fmt_str(
                                        "翻译历史/生词 {{count}} 条",
                                        &[("count", &translate_total_count.to_string())],
                                    ),
                                    pal,
                                ))
                            })
                            .when(gesture_scripts > 0, |r| {
                                r.child(status_pill(
                                    pal.accent,
                                    i18n::tr_zh_fmt_str(
                                        "Lua 脚本 {{count}} 个",
                                        &[("count", &gesture_scripts.to_string())],
                                    ),
                                    pal,
                                ))
                            })
                            .when(has_todo, |r| {
                                r.child(status_pill(
                                    pal.success,
                                    i18n::tr_zh_fmt_str(
                                        "待办清单：{{tasks}} 项任务 / {{lists}} 个列表",
                                        &[
                                            ("tasks", &todo_tasks.to_string()),
                                            ("lists", &todo_lists.to_string()),
                                        ],
                                    ),
                                    pal,
                                ))
                            })
                            .when(has_clipboard, |r| {
                                r.child(status_pill(
                                    pal.accent,
                                    i18n::tr_zh_fmt_str(
                                        "剪贴板：文本 {{text}} / 颜色 {{color}} / 图片 {{image}} / 文件 {{file}}",
                                        &[
                                            ("text", &clip_text.to_string()),
                                            ("color", &clip_color.to_string()),
                                            ("image", &clip_image.to_string()),
                                            ("file", &clip_file.to_string()),
                                        ],
                                    ),
                                    pal,
                                ))
                            })
                            .when(clip_skipped > 0, |r| {
                                r.child(status_pill(
                                    pal.warning,
                                    i18n::tr_zh_fmt_str(
                                        "已跳过超限大图 {{count}} 张",
                                        &[("count", &clip_skipped.to_string())],
                                    ),
                                    pal,
                                ))
                            })
                            .when(!has_any_content, |r| {
                                r.child(status_pill(
                                    pal.warning,
                                    i18n::tr_zh_str("该文件未包含可识别的数据模块"),
                                    pal,
                                ))
                            }),
                    )
                    // 保险备份提示
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg("shield-check", 13.5).text_color(pal.success))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str(
                                        "将按上方勾选范围选择性还原；覆盖前会自动在本机留存防误删保险备份",
                                    )),
                            ),
                    )
                    // 确认导入 / 取消按钮条
                    .child(
                        h_dir()
                            .w_full()
                            .flex_wrap()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                std_button(
                                    "bak-import-confirm",
                                    i18n::tr_zh_str("立即按所选还原"),
                                    BTN_H_STANDARD,
                                )
                                .primary()
                                .icon(t3k_btn_icon("check-circle-2"))
                                .disabled(!can_confirm_import)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !is_ipc_connected() {
                                        this.toast_text = Some((
                                            i18n::tr_zh_str("独立预览模式无法导入本地备份包"),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    }
                                    if !this.has_any_backup_scope_selected() {
                                        this.toast_text = Some((
                                            i18n::tr_zh_str("请至少勾选一项要备份或导出的数据模块"),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    }
                                    let mut pass = this
                                        .lazy_input_value(LazyInputSlot::BackupRestorePass, cx)
                                        .trim()
                                        .to_string();
                                    if pass.is_empty() && is_encrypted && !has_enc_pass {
                                        pass = this
                                            .lazy_input_value(LazyInputSlot::BackupPassphrase, cx)
                                            .trim()
                                            .to_string();
                                    }
                                    this.backup_page.backup_local_busy = true;
                                    this.toast_text =
                                        Some((i18n::tr_zh_str("正在按所选范围还原本地备份包..."), false));
                                    let q = this.pending_action_results.clone();
                                    let dirty = this.async_dirty.clone();
                                    let payload = json!({
                                        "path": path_for_import,
                                        "scope": this.build_backup_scope_json(),
                                        "passphrase": pass,
                                    });
                                    call_rpc("settings", "backup.importLocalPackage", payload, move |v| {
                                        if let Ok(mut g) = q.lock() {
                                            g.push(("_backup_import_local".to_string(), v));
                                        }
                                        dirty.store(true, Ordering::Release);
                                    });
                                    cx.notify();
                                })),
                            )
                            .child(
                                std_button("bak-import-cancel", i18n::tr_zh_str("取消"), BTN_H_STANDARD)
                                    .ghost()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.backup_page.backup_local_inspect_path = None;
                                        this.backup_page.backup_local_inspect_summary = None;
                                        this.backup_page.backup_local_requires_passphrase = false;
                                        if let Some(inp) = this.try_lazy_input(LazyInputSlot::BackupRestorePass).cloned() {
                                            inp.update(cx, |st, cx| st.set_value("", window, cx));
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
            })
    }

    pub(super) fn build_backup_payload(&self, cx: &Context<Self>) -> Value {
        use super::LazyInputSlot as S;
        json!({
            "enabled": self.backup_page.backup_enabled,
            "provider": self.backup_page.backup_provider,
            "autoBackupOnExit": self.backup_page.backup_auto_on_exit,
            "keepCount": self.backup_page.backup_keep_count.clamp(1, 100),
            "encryptionEnabled": self.backup_page.backup_encrypt,
            "folderPath": self.lazy_input_value(S::BackupFolder, cx).trim().to_string(),
            "webdavUrl": self.lazy_input_value(S::BackupWebdavUrl, cx).trim().to_string(),
            "webdavUsername": self.lazy_input_value(S::BackupWebdavUser, cx).trim().to_string(),
            "webdavPassword": self.lazy_input_value(S::BackupWebdavPass, cx),
            "s3Endpoint": self.lazy_input_value(S::BackupS3Endpoint, cx).trim().to_string(),
            "s3Region": self.lazy_input_value(S::BackupS3Region, cx).trim().to_string(),
            "s3Bucket": self.lazy_input_value(S::BackupS3Bucket, cx).trim().to_string(),
            "s3Prefix": self.lazy_input_value(S::BackupS3Prefix, cx).trim().to_string(),
            "s3AccessKeyId": self.lazy_input_value(S::BackupS3Ak, cx).trim().to_string(),
            "s3SecretKey": self.lazy_input_value(S::BackupS3Sk, cx),
            "s3ForcePathStyle": self.backup_page.backup_s3_path_style,
            "encryptionPassphrase": self.lazy_input_value(S::BackupPassphrase, cx),
            "scope": self.build_backup_scope_json(),
        })
    }
}
