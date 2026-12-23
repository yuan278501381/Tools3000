// ─────────────────────────────────────────────────────────────────────────────
// settings_system/backup_sync.rs — Issue #94 一键手动同步、双端冲突裁决、
//                                  细项覆盖透明展示与大模型密钥/兼容选项面板
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ipc_errors::friendly_backend_error;

/// 8 个可从后端 `backup_meta` 明文水合的懒加载输入槽位（密文口令槽位绝不回填）
pub(in crate::views::settings_view) const BACKUP_HYDRATABLE_SLOTS: [LazyInputSlot; 8] = [
    LazyInputSlot::BackupFolder,
    LazyInputSlot::BackupWebdavUrl,
    LazyInputSlot::BackupWebdavUser,
    LazyInputSlot::BackupS3Endpoint,
    LazyInputSlot::BackupS3Region,
    LazyInputSlot::BackupS3Bucket,
    LazyInputSlot::BackupS3Prefix,
    LazyInputSlot::BackupS3Ak,
];

/// 从 `ui_values["backup_meta"]` 统一提取后端权威备份设置对象（兼容 `{ settings: {...} }` 与裸对象）
pub(in crate::views::settings_view) fn extract_backup_settings_obj(meta: &Value) -> Option<&Value> {
    let s = meta.get("settings").unwrap_or(meta);
    s.is_object().then_some(s)
}

/// 按懒加载槽位读取缓存的备份字段字符串（单一事实源，供 `ensure_lazy_input` 与 `lazy_input_value` 共享）
pub(in crate::views::settings_view) fn resolve_cached_backup_field(
    meta: Option<&Value>,
    slot: LazyInputSlot,
) -> Option<String> {
    let key = slot.backup_field_key()?;
    let s = extract_backup_settings_obj(meta?)?;
    s.get(key).and_then(Value::as_str).map(ToString::to_string)
}

fn json_str_trimmed<'a>(obj: &'a Value, key: &str) -> &'a str {
    obj.get(key).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

fn required_connection_keys_for_provider(provider: &str) -> &'static [&'static str] {
    match provider {
        "s3" => &["s3Endpoint", "s3Bucket", "s3AccessKeyId"],
        "webdav" => &["webdavUrl"],
        "folder" => &["folderPath"],
        _ => &["folderPath"],
    }
}

/// 判断已保存的云备份配置是否满足重启后自动静默拉取云端快照列表条件
pub(super) fn should_auto_fetch_backup_snapshots(settings: &Value) -> bool {
    if !settings.get("enabled").and_then(Value::as_bool).unwrap_or(false) {
        return false;
    }
    match json_str_trimmed(settings, "provider") {
        "s3" => {
            !json_str_trimmed(settings, "s3Endpoint").is_empty()
                && !json_str_trimmed(settings, "s3Bucket").is_empty()
                && !json_str_trimmed(settings, "s3AccessKeyId").is_empty()
                && settings.get("hasS3SecretKey").and_then(Value::as_bool).unwrap_or(false)
        }
        "webdav" => !json_str_trimmed(settings, "webdavUrl").is_empty(),
        "folder" => !json_str_trimmed(settings, "folderPath").is_empty(),
        _ => false,
    }
}

/// 同步或立即备份前保存草稿的防空擦写判定计划
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BackupSyncSavePlan {
    /// 允许执行 `backup.saveSettings`（已注入 `fromSyncAction` 与 `preserveEmptyConnectionFields` 保护标记）
    SaveThenRun(Value),
    /// 表单当前 provider 必填连接字段全空（且后端缓存原本非空或缓存尚未加载）：
    /// 绝不调用 `backup.saveSettings` 覆盖硬盘，直接触发同步/备份由后端读取完好配置
    SkipSaveRunDirectly { rehydrate_from_cache: bool },
}

/// 评估同步/立即备份前的草稿保存安全性，彻底阻断空表单静默擦盘覆盖 config.json
pub(super) fn plan_backup_sync_save(
    provider: &str,
    mut draft_payload: Value,
    cached_meta: Option<&Value>,
) -> BackupSyncSavePlan {
    let required_keys = required_connection_keys_for_provider(provider);
    let draft_all_required_empty = required_keys
        .iter()
        .all(|k| json_str_trimmed(&draft_payload, k).is_empty());

    if draft_all_required_empty {
        if let Some(cached) = cached_meta.and_then(extract_backup_settings_obj) {
            let cached_has_any_required = required_keys
                .iter()
                .any(|k| !json_str_trimmed(cached, k).is_empty());
            if cached_has_any_required {
                return BackupSyncSavePlan::SkipSaveRunDirectly {
                    rehydrate_from_cache: true,
                };
            }
        } else {
            return BackupSyncSavePlan::SkipSaveRunDirectly {
                rehydrate_from_cache: false,
            };
        }
    }

    if let Some(obj) = draft_payload.as_object_mut() {
        obj.insert("fromSyncAction".into(), json!(true));
        obj.insert("preserveEmptyConnectionFields".into(), json!(true));
    }
    BackupSyncSavePlan::SaveThenRun(draft_payload)
}

/// 将后端 `syncState` 枚举映射为人类友好的多语言状态文案与语义色阶
pub(super) fn sync_state_meta(state: &str) -> (&'static str, &'static str) {
    match state {
        "in_sync" => ("success", "本机与云端已同步"),
        "push_recommended" => ("accent", "本机有新改动，建议推送同步"),
        "pull_recommended" => ("accent", "云端有更新快照，建议拉取合并"),
        "conflict" => ("warning", "检测到双端并发改动，请选择同步方向"),
        "no_remote" => ("muted", "云端尚无快照，首次同步将推送本机配置"),
        _ => ("muted", "尚未检测云端同步状态"),
    }
}

/// 生成单条同步覆盖细项徽章（纯矢量图标 + 清晰中文，通过 i18n::tr_zh_str 自动翻 16 语种）
fn sync_coverage_chip(icon: &'static str, label_zh: &'static str, pal: GpuiPalette) -> Div {
    h_dir()
        .px(px(9.0))
        .py(px(2.5))
        .rounded(px(999.0))
        .bg(pal.surface_bg)
        .border_1()
        .border_color(pal.border_hairline)
        .items_center()
        .gap(px(5.0))
        .child(lucide_svg(icon, 11.5).flex_shrink_0().text_color(pal.accent_text))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(pal.text_secondary)
                .child(i18n::tr_zh_str(label_zh)),
        )
}

impl SettingsAppView {
    /// 统一读取后端已缓存的云备份设置对象（单一事实源：`ui_values["backup_meta"]`）
    pub(in crate::views::settings_view) fn backup_settings_cached(&self) -> Option<&Value> {
        self.ui_values
            .get("backup_meta")
            .and_then(extract_backup_settings_obj)
    }

    /// 按槽位读取缓存的备份字段值（供 `ensure_lazy_input` 与 `lazy_input_value` 共享）
    pub(in crate::views::settings_view) fn backup_cached_field(
        &self,
        slot: LazyInputSlot,
    ) -> Option<String> {
        resolve_cached_backup_field(self.ui_values.get("backup_meta"), slot)
    }

    /// 使用后端设置对象向当前存在的备份明文懒输入框回填数据（返回是否至少触及一个已创建槽位）
    pub(in crate::views::settings_view) fn hydrate_backup_inputs_from_settings(
        &mut self,
        s: &Value,
        only_if_empty: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut touched_any = false;
        for slot in BACKUP_HYDRATABLE_SLOTS {
            if let (Some(inp), Some(key)) = (self.try_lazy_input(slot).cloned(), slot.backup_field_key()) {
                touched_any = true;
                if let Some(val) = s.get(key).and_then(Value::as_str) {
                    let current = inp.read(cx).value().to_string();
                    if only_if_empty && !current.trim().is_empty() {
                        continue;
                    }
                    if current != val {
                        let owned = val.to_string();
                        inp.update(cx, |st, cx| st.set_value(owned, window, cx));
                    }
                }
            }
        }
        touched_any
    }

    /// 当 `Backup*` 懒输入框在当前上下文处于活跃态时，确保立刻从已缓存 `backup_meta` 完成水合；
    /// 若尚未拉取过后端备份设置，则立即经唯一通道 `_backup_settings` 补发请求。
    pub(in crate::views::settings_view) fn sync_backup_inputs_hydration_state(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.backup_hydrated {
            if let Some(cached) = self.backup_settings_cached().cloned() {
                if self.hydrate_backup_inputs_from_settings(&cached, false, window, cx) {
                    self.backup_hydrated = true;
                }
            } else if is_ipc_connected()
                && !self
                    .ui_flags
                    .get("backup_settings_requested")
                    .copied()
                    .unwrap_or(false)
            {
                self.ui_flags.insert("backup_settings_requested".into(), true);
                self.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
            }
        }
    }

    /// 唯一通道消费 `_backup_settings` 回包：更新缓存、水合表单，并在凭据就绪时每会话静默自动拉取一次云端快照
    pub(in crate::views::settings_view) fn on_backup_settings_received(
        &mut self,
        v: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(folders) = v.get("detectedFolders").and_then(Value::as_array) {
            self.backup_detected_folders = folders.clone();
        }
        self.ui_values.insert("backup_meta".into(), v);
        if let Some(s) = self.backup_settings_cached().cloned() {
            self.hydrate_backup_form(&s, window, cx);
            if is_ipc_connected()
                && !self
                    .ui_flags
                    .get("backup_snapshots_auto_loaded")
                    .copied()
                    .unwrap_or(false)
                && should_auto_fetch_backup_snapshots(&s)
            {
                self.ui_flags.insert("backup_snapshots_auto_loaded".into(), true);
                self.fetch_rpc_into("_backup_snapshots", "backup.listSnapshots", json!({}), cx);
            }
        }
    }

    /// 触发「防空校验保存草稿 -> 立即手动同步」全闭环（支持 auto / push / pull_latest）
    pub(super) fn trigger_manual_sync(
        &mut self,
        direction: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            self.toast_text = Some((i18n::tr_zh_str("独立预览模式无法执行云端同步"), true));
            cx.notify();
            return;
        }
        if !self.has_any_backup_scope_selected() {
            self.toast_text = Some((
                i18n::tr_zh_str("请至少勾选一项要备份或导出的数据模块"),
                true,
            ));
            cx.notify();
            return;
        }
        self.backup_sync_busy = true;
        let tip = match direction {
            "push" => i18n::tr_zh_str("正在保存配置并将本机最新快照推送至云端..."),
            "pull_latest" => i18n::tr_zh_str("正在拉取云端最新快照并安全合并至本机..."),
            _ => i18n::tr_zh_str("正在检查云端状态并执行一键手动同步..."),
        };
        self.toast_text = Some((tip, false));

        let payload = self.build_backup_payload(cx);
        match plan_backup_sync_save(
            &self.backup_provider,
            payload,
            self.ui_values.get("backup_meta"),
        ) {
            BackupSyncSavePlan::SaveThenRun(protected_payload) => {
                let key = match direction {
                    "push" => "__bak_save_then_sync_push",
                    "pull_latest" => "__bak_save_then_sync_pull",
                    _ => "__bak_save_then_sync_auto",
                };
                self.fetch_rpc_into(key, "backup.saveSettings", protected_payload, cx);
            }
            BackupSyncSavePlan::SkipSaveRunDirectly { rehydrate_from_cache } => {
                if rehydrate_from_cache {
                    if let Some(cached) = self.backup_settings_cached().cloned() {
                        if self.hydrate_backup_inputs_from_settings(&cached, true, window, cx) {
                            self.backup_hydrated = true;
                        }
                    }
                } else {
                    self.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
                }
                let pass = self.lazy_input_value(LazyInputSlot::BackupPassphrase, cx);
                self.dispatch_backup_action_rpc(
                    "_backup_sync_done",
                    "backup.syncNow",
                    json!({
                        "direction": direction,
                        "passphrase": pass,
                    }),
                );
            }
        }
        cx.notify();
    }

    /// 触发「防空校验保存草稿 -> 立即备份」全闭环（共享防空擦写护栏）
    pub(super) fn trigger_backup_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.toast_text = Some((i18n::tr_zh_str("独立预览模式无法执行云端备份"), true));
            cx.notify();
            return;
        }
        if !self.has_any_backup_scope_selected() {
            self.toast_text = Some((
                i18n::tr_zh_str("请至少勾选一项要备份或导出的数据模块"),
                true,
            ));
            cx.notify();
            return;
        }
        self.backup_sync_busy = true;
        self.toast_text = Some((i18n::tr_zh_str("正在保存草稿并执行云端快照备份..."), false));

        let payload = self.build_backup_payload(cx);
        match plan_backup_sync_save(
            &self.backup_provider,
            payload,
            self.ui_values.get("backup_meta"),
        ) {
            BackupSyncSavePlan::SaveThenRun(protected_payload) => {
                self.fetch_rpc_into("__bak_save_then_run", "backup.saveSettings", protected_payload, cx);
            }
            BackupSyncSavePlan::SkipSaveRunDirectly { rehydrate_from_cache } => {
                if rehydrate_from_cache {
                    if let Some(cached) = self.backup_settings_cached().cloned() {
                        if self.hydrate_backup_inputs_from_settings(&cached, true, window, cx) {
                            self.backup_hydrated = true;
                        }
                    }
                } else {
                    self.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
                }
                self.dispatch_backup_action_rpc("_backup_now_done", "backup.backupNow", json!({}));
            }
        }
        cx.notify();
    }

    /// 消费 `fetch_rpc_into` 返回的备份/同步链式前置 RPC（返回 true 表示已消费）
    pub(in crate::views::settings_view) fn handle_backup_sync_rpc_result(
        &mut self,
        key: &str,
        v: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        match key {
            "__bak_save_then_run" => {
                if !v.get("success").and_then(Value::as_bool).unwrap_or(false) {
                    self.backup_sync_busy = false;
                    let err = v
                        .get("errorCode")
                        .or_else(|| v.get("error"))
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| i18n::tr_zh_str("保存云端备份配置失败"));
                    self.toast_text = Some((err, true));
                    return true;
                }
                self.dispatch_backup_action_rpc("_backup_now_done", "backup.backupNow", json!({}));
                true
            }
            "__bak_save_then_sync_auto"
            | "__bak_save_then_sync_push"
            | "__bak_save_then_sync_pull" => {
                if !v.get("success").and_then(Value::as_bool).unwrap_or(false) {
                    self.backup_sync_busy = false;
                    let err = v
                        .get("errorCode")
                        .or_else(|| v.get("error"))
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| i18n::tr_zh_str("保存云端同步配置失败"));
                    self.toast_text = Some((err, true));
                    return true;
                }
                let direction = match key {
                    "__bak_save_then_sync_push" => "push",
                    "__bak_save_then_sync_pull" => "pull_latest",
                    _ => "auto",
                };
                let pass = self.lazy_input_value(LazyInputSlot::BackupPassphrase, cx);
                self.dispatch_backup_action_rpc(
                    "_backup_sync_done",
                    "backup.syncNow",
                    json!({
                        "direction": direction,
                        "passphrase": pass,
                    }),
                );
                true
            }
            "_backup_sync_status" => {
                self.backup_sync_busy = false;
                if v.get("success").and_then(Value::as_bool).unwrap_or(false) {
                    self.backup_sync_status = Some(v.clone());
                    if let Some(arr) = v.get("snapshots").and_then(Value::as_array) {
                        self.backup_snapshots = arr.clone();
                    }
                    let state = v.get("syncState").and_then(Value::as_str).unwrap_or("");
                    let (_, label_zh) = sync_state_meta(state);
                    self.toast_text = Some((i18n::tr_zh_str(label_zh), state == "conflict"));
                } else {
                    let err = v
                        .get("errorCode")
                        .or_else(|| v.get("error"))
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| i18n::tr_zh_str("检查云端同步状态失败"));
                    self.toast_text = Some((err, true));
                }
                true
            }
            _ => false,
        }
    }

    fn dispatch_backup_action_rpc(&self, tag: &'static str, method: &'static str, params: Value) {
        let q = self.pending_action_results.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", method, params, move |resp| {
            if let Ok(mut g) = q.lock() {
                g.push((tag.to_string(), resp));
            }
            dirty.store(true, Ordering::Release);
        });
    }

    /// 消费 `_backup_now_done` / `_backup_sync_done` 异步操作结果
    pub(super) fn handle_backup_sync_action(
        &mut self,
        tag: &str,
        val: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        match tag {
            "_backup_now_done" => {
                self.backup_sync_busy = false;
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    let snap = val
                        .get("snapshotName")
                        .and_then(Value::as_str)
                        .unwrap_or(".t3kpack");
                    let bytes = val.get("bytesTransferred").and_then(Value::as_u64).unwrap_or(0);
                    let msg = i18n::tr_zh_fmt_str(
                        "云端备份完成：{{name}}（{{size}}）",
                        &[("name", snap), ("size", &format_bytes_human(bytes))],
                    );
                    self.backup_last_status = Some(msg.clone());
                    self.toast_text = Some((msg, false));
                    self.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
                    self.fetch_rpc_into("_backup_snapshots", "backup.listSnapshots", json!({}), cx);
                } else {
                    let err = val
                        .get("errorCode")
                        .or_else(|| val.get("error"))
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| i18n::tr_zh_str("云端备份失败"));
                    self.backup_last_status = Some(err.clone());
                    self.toast_text = Some((err, true));
                }
                true
            }
            "_backup_sync_done" => {
                self.backup_sync_busy = false;
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                let state = val.get("syncState").and_then(Value::as_str).unwrap_or("");
                let direction = val.get("syncDirection").and_then(Value::as_str).unwrap_or("");
                if state == "conflict" {
                    self.backup_sync_status = Some(val.clone());
                    self.toast_text = Some((
                        i18n::tr_zh_str("检测到本机与云端均有新改动，请在同步卡片中选择覆盖方向"),
                        true,
                    ));
                    return true;
                }
                if ok {
                    self.backup_sync_status = Some(val.clone());
                    let msg = match direction {
                        "push" => {
                            let snap = val.get("snapshotName").and_then(Value::as_str).unwrap_or(".t3kpack");
                            i18n::tr_zh_fmt_str("手动同步完成：已将本机最新配置推送至云端（{{name}}）", &[("name", snap)])
                        }
                        "pull" => {
                            let scripts = val.get("restoredGestureScripts").and_then(Value::as_u64).unwrap_or(0);
                            let todos = val.get("restoredTodoTasks").and_then(Value::as_u64).unwrap_or(0);
                            let secrets = val.get("restoredApiSecrets").and_then(Value::as_u64).unwrap_or(0);
                            i18n::tr_zh_fmt_str(
                                "手动同步完成：已拉取云端最新配置并安全合并（脚本 {{scripts}} / 待办 {{todos}} / 密钥 {{secrets}}）",
                                &[
                                    ("scripts", &scripts.to_string()),
                                    ("todos", &todos.to_string()),
                                    ("secrets", &secrets.to_string()),
                                ],
                            )
                        }
                        _ => i18n::tr_zh_str("本机与云端配置已是最新一致状态，无需重复传输"),
                    };
                    self.backup_last_status = Some(msg.clone());
                    self.toast_text = Some((msg, false));
                    if direction == "pull" {
                        self.fetch_domain_for_page("general", cx);
                        self.fetch_domain_for_page("gesture", cx);
                    }
                    self.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
                    self.fetch_rpc_into("_backup_snapshots", "backup.listSnapshots", json!({}), cx);
                } else {
                    let err = val
                        .get("errorCode")
                        .or_else(|| val.get("error"))
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| i18n::tr_zh_str("手动同步失败，请检查云端连接与加密口令"));
                    self.backup_last_status = Some(err.clone());
                    self.toast_text = Some((err, true));
                }
                true
            }
            _ => false,
        }
    }

    /// 渲染细项覆盖矩阵与大模型密钥 / 本机路径兼容开关（嵌入作用域面板底部）
    pub(super) fn render_sync_compat_and_secrets_row(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let enc_ready = self.backup_encrypt || self.backup_local_export_encrypt;
        v_flex()
            .w_full()
            .gap(px(8.0))
            .pt(px(4.0))
            .child(flat_divider(pal))
            // 细项透明化预览（响应 Issue #94：让用户清晰确认手势、默认尺寸、划词搜索引擎等全覆盖）
            .child(
                v_flex()
                    .w_full()
                    .gap(px(5.0))
                    .child(
                        div()
                            .w_full()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(i18n::tr_zh_str("「基础设置」跨设备同步涵盖以下详细配置：")),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .flex_wrap()
                            .gap(px(5.0))
                            .child(sync_coverage_chip("sliders-horizontal", "外观与偏好", pal))
                            .child(sync_coverage_chip("mouse-pointer-click", "鼠标手势与多应用规则", pal))
                            .child(sync_coverage_chip("maximize-2", "默认窗口尺寸与贴图缩放", pal))
                            .child(sync_coverage_chip("search", "划词与快捷搜索引擎", pal))
                            .child(sync_coverage_chip("zap", "动作流与超级面板", pal))
                            .child(sync_coverage_chip("text-cursor-input", "文本扩展短语库", pal))
                            .child(sync_coverage_chip("book-open", "翻译历史与生词本", pal))
                            .child(sync_coverage_chip("layout-grid", "WindowKit 分屏与规则", pal)),
                    ),
            )
            // 跨机安全与向后/向前兼容策略开关
            .child(
                h_dir()
                    .w_full()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        selectable_chip(
                            "bak-scope-api-secrets",
                            if enc_ready {
                                i18n::tr_zh_str("同步翻译/OCR 大模型 API 密钥（端到端加密重封装）")
                            } else {
                                i18n::tr_zh_str("同步翻译/OCR 大模型 API 密钥（需先启用端到端加密）")
                            },
                            self.backup_scope_api_secrets && enc_ready,
                            pal,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.backup_encrypt && !this.backup_local_export_encrypt {
                                this.backup_encrypt = true;
                                this.backup_scope_api_secrets = true;
                                this.toast_text = Some((
                                    i18n::tr_zh_str("已自动开启端到端 AES-256 加密以安全同步大模型密钥，请填写加密口令"),
                                    false,
                                ));
                            } else {
                                this.backup_scope_api_secrets = !this.backup_scope_api_secrets;
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        selectable_chip(
                            "bak-scope-preserve-paths",
                            i18n::tr_zh_str("恢复时保留本机专属保存目录（防跨盘符覆盖）"),
                            self.backup_scope_preserve_local_paths,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.backup_scope_preserve_local_paths = !this.backup_scope_preserve_local_paths;
                            cx.notify();
                        })),
                    ),
            )
            .child(
                h_dir()
                    .gap(px(6.0))
                    .items_center()
                    .child(lucide_svg("shield-check", 13.0).flex_shrink_0().text_color(pal.success))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str(
                                "前后向版本兼容保障：采用受控深度合并还原，旧快照绝不抹除新版新增功能键，未来新版兼容快照也可安全降级读取",
                            )),
                    ),
            )
    }

    /// 渲染一键手动同步操作栏与双端冲突裁决横幅（嵌入云同步卡片操作区）
    pub(super) fn render_manual_sync_bar(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> Div {
        let sync_state = self
            .backup_sync_status
            .as_ref()
            .and_then(|v| v.get("syncState"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let (tone, state_zh) = sync_state_meta(sync_state);
        let pill_color = match tone {
            "success" => pal.success,
            "accent" => pal.accent,
            "warning" => pal.warning,
            _ => pal.text_muted,
        };
        let meta_settings = self.backup_settings_cached();
        let last_synced_at = meta_settings
            .and_then(|s| s.get("lastSyncedAtIso"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let is_conflict = sync_state == "conflict";
        let remote_machine = self
            .backup_sync_status
            .as_ref()
            .and_then(|v| v.get("remoteLatestMachine"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let remote_time = self
            .backup_sync_status
            .as_ref()
            .and_then(|v| v.get("remoteLatestModifiedAt"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let remote_version = self
            .backup_sync_status
            .as_ref()
            .and_then(|v| v.get("remoteLatestAppVersion"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let remote_time_with_ver = if !remote_time.is_empty() && !remote_version.is_empty() {
            format!("{} · v{}", remote_time, remote_version.trim_start_matches('v'))
        } else if !remote_time.is_empty() {
            remote_time.to_string()
        } else if !remote_version.is_empty() {
            format!("v{}", remote_version.trim_start_matches('v'))
        } else {
            String::new()
        };

        v_flex()
            .w_full()
            .p(px(11.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(if is_conflict { pal.warning } else { pal.border_subtle })
            .gap(px(9.0))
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
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("refresh-cw", 13.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("多设备一键手动同步")),
                                    )
                                    .when(!sync_state.is_empty(), |r| {
                                        r.child(status_pill(pill_color, i18n::tr_zh_str(state_zh), pal))
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(if !last_synced_at.is_empty() {
                                        i18n::tr_zh_fmt_str(
                                            "最近同步：{{time}} · 智能判断本机推送或云端拉取，新设备不误覆盖旧配置",
                                            &[("time", last_synced_at)],
                                        )
                                    } else {
                                        i18n::tr_zh_str("智能比对本机与云端差异，新电脑首次同步优先拉取，冲突时由你决定方向")
                                    }),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("bak-manual-sync-btn", i18n::tr_zh_str("立即手动同步"), BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .disabled(self.backup_sync_busy || !self.has_any_backup_scope_selected())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.trigger_manual_sync("auto", window, cx);
                                    })),
                            )
                            .child(
                                std_button("bak-pull-latest-btn", i18n::tr_zh_str("拉取云端最新"), BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("download"))
                                    .disabled(self.backup_sync_busy || !self.has_any_backup_scope_selected())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.trigger_manual_sync("pull_latest", window, cx);
                                    })),
                            )
                            .child(
                                std_button("bak-check-sync-btn", i18n::tr_zh_str("检查状态"), BTN_H_STANDARD)
                                    .ghost()
                                    .icon(t3k_btn_icon("activity"))
                                    .disabled(self.backup_sync_busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.backup_sync_busy = true;
                                        let payload = this.build_backup_payload(cx);
                                        this.fetch_rpc_into("_backup_sync_status", "backup.checkSyncStatus", payload, cx);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when(is_conflict, |col| {
                let detail = if !remote_machine.is_empty() && !remote_time_with_ver.is_empty() {
                    i18n::tr_zh_fmt_str(
                        "云端最新快照来自设备「{{machine}}」（{{time}}），同时本机也有未上传的新改动。请选择本次同步方向：",
                        &[("machine", remote_machine), ("time", remote_time_with_ver.as_str())],
                    )
                } else {
                    i18n::tr_zh_str("检测到本机与云端同时存在新的修改。为避免误覆盖，请手动选择本次同步方向：")
                };
                col.child(flat_divider(pal)).child(
                    v_flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w_full()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.warning)
                                .child(detail),
                        )
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .flex_wrap()
                                .child(
                                    std_button("bak-conflict-push", i18n::tr_zh_str("以本机为准推送云端"), BTN_H_COMPACT)
                                        .outline()
                                        .icon(t3k_btn_icon("upload"))
                                        .disabled(self.backup_sync_busy)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.trigger_manual_sync("push", window, cx);
                                        })),
                                )
                                .child(
                                    std_button("bak-conflict-pull", i18n::tr_zh_str("拉取云端最新合并本机"), BTN_H_COMPACT)
                                        .outline()
                                        .icon(t3k_btn_icon("download"))
                                        .disabled(self.backup_sync_busy)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.trigger_manual_sync("pull_latest", window, cx);
                                        })),
                                ),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::backup::{
        extract_file_basename, is_encrypted_snapshot_filename, snapshot_format_badge,
        BackupScopeDraft,
    };
    use super::*;

    #[test]
    fn sync_state_meta_covers_all_sync_states() {
        assert_eq!(sync_state_meta("in_sync").0, "success");
        assert_eq!(sync_state_meta("push_recommended").0, "accent");
        assert_eq!(sync_state_meta("pull_recommended").0, "accent");
        assert_eq!(sync_state_meta("conflict").0, "warning");
        assert_eq!(sync_state_meta("no_remote").0, "muted");
        assert_eq!(sync_state_meta("unknown").0, "muted");
    }

    #[test]
    fn snapshot_filename_helpers_recognize_v2_v1_and_encrypted_packs() {
        assert!(is_encrypted_snapshot_filename("tools3000-backup-20261216.enc.t3kpack"));
        assert!(is_encrypted_snapshot_filename("tools3000-backup-20261216.enc.t3kbak"));
        assert!(is_encrypted_snapshot_filename("legacy.t3kbak.enc"));
        assert!(!is_encrypted_snapshot_filename("tools3000-backup-20261216.t3kpack"));
        assert!(!is_encrypted_snapshot_filename("tools3000-backup-20261216.t3kbak"));

        assert_eq!(
            snapshot_format_badge("tools3000-backup-20261216.t3kpack"),
            Some("v2 .t3kpack")
        );
        assert_eq!(
            snapshot_format_badge("tools3000-backup-20261216.enc.t3kpack"),
            Some("v2 .t3kpack")
        );
        assert_eq!(
            snapshot_format_badge("tools3000-backup-20261216.t3kbak"),
            Some("v1 .t3kbak")
        );
        assert_eq!(
            snapshot_format_badge("tools3000-backup-20261216.enc.t3kbak"),
            Some("v1 .t3kbak")
        );
        assert_eq!(snapshot_format_badge("config.json"), None);
    }

    #[test]
    fn extract_file_basename_handles_windows_and_posix_paths() {
        assert_eq!(
            extract_file_basename(r"C:\Users\Alice\Desktop\my-backup.enc.t3kpack"),
            "my-backup.enc.t3kpack"
        );
        assert_eq!(
            extract_file_basename("/tmp/backups/pack.t3kpack"),
            "pack.t3kpack"
        );
        assert_eq!(extract_file_basename("plain.json"), "plain.json");
    }

    #[test]
    fn backup_scope_draft_roundtrip_and_clamps_guardrails() {
        let mut draft = BackupScopeDraft::default();
        assert_eq!(
            draft.to_json(),
            json!({
                "includeSettings": true,
                "includeGestureScripts": true,
                "includeTodo": true,
                "includeClipboard": false,
                "includeApiSecrets": false,
                "preserveMachineLocalPaths": true,
                "clipboardText": true,
                "clipboardColor": true,
                "clipboardImage": false,
                "clipboardFile": false,
                "clipboardMaxImageKb": 2048,
                "clipboardMaxTotalImageMb": 16,
                "clipboardMaxItems": 500,
            })
        );

        draft.apply_from_settings(&json!({
            "scope": {
                "includeSettings": false,
                "includeClipboard": true,
                "includeApiSecrets": true,
                "preserveMachineLocalPaths": false,
                "clipboardImage": true,
                "clipboardFile": true,
                "clipboardMaxImageKb": 999999,
                "clipboardMaxTotalImageMb": 0,
                "clipboardMaxItems": 99999
            }
        }));
        assert!(!draft.include_settings);
        assert!(draft.include_gesture_scripts);
        assert!(draft.include_todo);
        assert!(draft.include_clipboard);
        assert!(draft.include_api_secrets);
        assert!(!draft.preserve_machine_local_paths);
        assert!(draft.clipboard_image);
        assert!(draft.clipboard_file);
        assert_eq!(draft.clipboard_max_image_kb, 16384);
        assert_eq!(draft.clipboard_max_total_image_mb, 1);
        assert_eq!(draft.clipboard_max_items, 5000);
    }

    #[test]
    fn backup_meta_single_source_hydrates_all_lazy_slots_across_recreation() {
        let meta_wrapped = json!({
            "success": true,
            "settings": {
                "enabled": true,
                "provider": "s3",
                "folderPath": r"D:\Sync\Tools3000Backups",
                "webdavUrl": "https://dav.example.com/t3k",
                "webdavUsername": "alice@example.com",
                "s3Endpoint": "https://acct.r2.cloudflarestorage.com",
                "s3Region": "auto",
                "s3Bucket": "tools3000-cloud",
                "s3Prefix": "tools3000-backups/",
                "s3AccessKeyId": "AKIA_REAL_USER_KEY",
                "hasS3SecretKey": true
            }
        });

        // 模拟 Simple 模式折叠展开或 Simple->Standard 重建 LazyInputSlot：
        // 全部 8 个非密文槽位必须从唯一权威数据源 ui_values["backup_meta"] 精确水合
        assert_eq!(
            resolve_cached_backup_field(Some(&meta_wrapped), LazyInputSlot::BackupFolder).as_deref(),
            Some(r"D:\Sync\Tools3000Backups")
        );
        assert_eq!(
            resolve_cached_backup_field(Some(&meta_wrapped), LazyInputSlot::BackupWebdavUrl).as_deref(),
            Some("https://dav.example.com/t3k")
        );
        assert_eq!(
            resolve_cached_backup_field(Some(&meta_wrapped), LazyInputSlot::BackupWebdavUser).as_deref(),
            Some("alice@example.com")
        );
        assert_eq!(
            resolve_cached_backup_field(Some(&meta_wrapped), LazyInputSlot::BackupS3Endpoint).as_deref(),
            Some("https://acct.r2.cloudflarestorage.com")
        );
        assert_eq!(
            resolve_cached_backup_field(Some(&meta_wrapped), LazyInputSlot::BackupS3Region).as_deref(),
            Some("auto")
        );
        assert_eq!(
            resolve_cached_backup_field(Some(&meta_wrapped), LazyInputSlot::BackupS3Bucket).as_deref(),
            Some("tools3000-cloud")
        );
        assert_eq!(
            resolve_cached_backup_field(Some(&meta_wrapped), LazyInputSlot::BackupS3Prefix).as_deref(),
            Some("tools3000-backups/")
        );
        assert_eq!(
            resolve_cached_backup_field(Some(&meta_wrapped), LazyInputSlot::BackupS3Ak).as_deref(),
            Some("AKIA_REAL_USER_KEY")
        );
        // 兼容直接裸 settings 对象
        assert_eq!(
            resolve_cached_backup_field(meta_wrapped.get("settings"), LazyInputSlot::BackupS3Bucket)
                .as_deref(),
            Some("tools3000-cloud")
        );
        // 密文口令槽位绝不通过缓存明文水合
        for secret_slot in [
            LazyInputSlot::BackupWebdavPass,
            LazyInputSlot::BackupS3Sk,
            LazyInputSlot::BackupPassphrase,
            LazyInputSlot::BackupRestorePass,
        ] {
            assert_eq!(resolve_cached_backup_field(Some(&meta_wrapped), secret_slot), None);
        }
        assert_eq!(resolve_cached_backup_field(None, LazyInputSlot::BackupS3Endpoint), None);
    }

    #[test]
    fn plan_backup_sync_save_blocks_empty_wipe_and_tags_valid_drafts() {
        let cached_s3 = json!({
            "settings": {
                "enabled": true,
                "provider": "s3",
                "s3Endpoint": "https://acct.r2.cloudflarestorage.com",
                "s3Region": "auto",
                "s3Bucket": "my-bucket",
                "s3Prefix": "tools3000-backups/",
                "s3AccessKeyId": "AKIA_SAVED",
                "webdavUrl": "https://dav.example.com/t3k",
                "folderPath": r"D:\OneDrive\Tools3000Backups"
            }
        });
        let empty_draft = json!({
            "enabled": true,
            "provider": "s3",
            "folderPath": "",
            "webdavUrl": "",
            "s3Endpoint": "",
            "s3Region": "",
            "s3Bucket": "",
            "s3Prefix": "",
            "s3AccessKeyId": ""
        });

        // 1. Issue #339 核心回归：表单 S3 必填字段全空但缓存非空 -> 绝不调用 saveSettings 擦盘
        assert_eq!(
            plan_backup_sync_save("s3", empty_draft.clone(), Some(&cached_s3)),
            BackupSyncSavePlan::SkipSaveRunDirectly {
                rehydrate_from_cache: true
            }
        );
        // 2. WebDAV / Folder 同样拦截空表单擦盘
        assert_eq!(
            plan_backup_sync_save("webdav", empty_draft.clone(), Some(&cached_s3)),
            BackupSyncSavePlan::SkipSaveRunDirectly {
                rehydrate_from_cache: true
            }
        );
        assert_eq!(
            plan_backup_sync_save("folder", empty_draft.clone(), Some(&cached_s3)),
            BackupSyncSavePlan::SkipSaveRunDirectly {
                rehydrate_from_cache: true
            }
        );
        // 3. 尚未拉取到后端 backup_meta 且表单为空 -> 同样跳过 saveSettings 防盲擦
        assert_eq!(
            plan_backup_sync_save("s3", empty_draft, None),
            BackupSyncSavePlan::SkipSaveRunDirectly {
                rehydrate_from_cache: false
            }
        );
        // 4. 表单包含有效非空连接字段 -> 允许保存并强制注入后端防空双保险标志
        let valid_draft = json!({
            "enabled": true,
            "provider": "s3",
            "s3Endpoint": "https://acct.r2.cloudflarestorage.com",
            "s3Bucket": "my-bucket",
            "s3AccessKeyId": "AKIA_SAVED"
        });
        match plan_backup_sync_save("s3", valid_draft, Some(&cached_s3)) {
            BackupSyncSavePlan::SaveThenRun(out) => {
                assert_eq!(out.get("fromSyncAction").and_then(Value::as_bool), Some(true));
                assert_eq!(
                    out.get("preserveEmptyConnectionFields").and_then(Value::as_bool),
                    Some(true)
                );
                assert_eq!(
                    out.get("s3Bucket").and_then(Value::as_str),
                    Some("my-bucket")
                );
            }
            other => panic!("expected SaveThenRun, got {other:?}"),
        }
    }

    #[test]
    fn should_auto_fetch_backup_snapshots_checks_enabled_and_provider_credentials() {
        assert!(!should_auto_fetch_backup_snapshots(&json!({
            "enabled": false,
            "provider": "s3",
            "s3Endpoint": "https://r2.example.com",
            "s3Bucket": "bkt",
            "s3AccessKeyId": "ak",
            "hasS3SecretKey": true
        })));
        assert!(!should_auto_fetch_backup_snapshots(&json!({
            "enabled": true,
            "provider": "s3",
            "s3Endpoint": "https://r2.example.com",
            "s3Bucket": "bkt",
            "s3AccessKeyId": "ak",
            "hasS3SecretKey": false
        })));
        assert!(should_auto_fetch_backup_snapshots(&json!({
            "enabled": true,
            "provider": "s3",
            "s3Endpoint": "https://r2.example.com",
            "s3Bucket": "bkt",
            "s3AccessKeyId": "ak",
            "hasS3SecretKey": true
        })));
        assert!(should_auto_fetch_backup_snapshots(&json!({
            "enabled": true,
            "provider": "webdav",
            "webdavUrl": "https://dav.example.com/t3k"
        })));
        assert!(!should_auto_fetch_backup_snapshots(&json!({
            "enabled": true,
            "provider": "webdav",
            "webdavUrl": "   "
        })));
        assert!(should_auto_fetch_backup_snapshots(&json!({
            "enabled": true,
            "provider": "folder",
            "folderPath": r"D:\OneDrive\Tools3000Backups"
        })));
        assert!(!should_auto_fetch_backup_snapshots(&json!({
            "enabled": true,
            "provider": "folder",
            "folderPath": ""
        })));
    }
}
