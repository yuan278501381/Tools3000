// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/data_dir_migration.rs — 安装版自定义数据目录状态解析、RPC 协调与迁移确认弹窗
//
// 职责：
//   1. 解析 general.getSettings / app.getSystemInfo 中的数据目录与回退状态；
//   2. 统一消费 system.browseDataDirTarget / system.inspectDataDirTarget / system.migrateDataDir 异步回包；
//   3. 将全部后端校验 reason 码映射为 16 语种人类友好提示（零 Emoji、RTL 路径隔离）；
//   4. 渲染常规页卡片内的状态徽章/离线回退提示/操作按钮，以及高质感 DataDirMigrationModal。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ui_primitives::truncated_text_with_tooltip;

/// 常规页数据目录展示状态快照（安全默认兼容旧后端）
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views::settings_view) struct DataDirDisplayInfo {
    pub data_dir: String,
    pub default_data_dir: String,
    pub is_portable: bool,
    pub is_custom_data_dir: bool,
    pub custom_data_dir_fallback_active: bool,
    pub configured_custom_data_dir: String,
}

/// 迁移/接管/恢复默认确认弹窗状态
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views) struct DataDirMigrationModalState {
    pub is_reset_to_default: bool,
    pub fallback_active: bool,
    pub current_dir: String,
    pub selected_dir: String,
    pub effective_target_dir: String,
    pub default_data_dir: String,
    pub adopt_dir: String,
    pub auto_appended_subdir: bool,
    pub has_existing_data: bool,
    pub can_migrate: bool,
    pub estimated_bytes: u64,
    pub has_estimated_bytes: bool,
    pub target_free_bytes: u64,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DataDirInspectionOutcome {
    Cancelled,
    Error(String),
    Ready(DataDirMigrationModalState),
}

const DOMAIN_KEY_BROWSE_RES: &str = "__data_dir_browse_res";
const DOMAIN_KEY_RESET_INSPECT_RES: &str = "__data_dir_reset_inspect_res";
const DOMAIN_KEY_MIGRATE_RES: &str = "__data_dir_migrate_res";

const FLAG_BROWSING: &str = "data_dir_browsing";
const FLAG_INSPECTING_RESET: &str = "data_dir_inspecting_reset";
pub(in crate::views::settings_view) const FLAG_DATA_DIR_MIGRATING: &str = "data_dir_migrating";
const STR_MIGRATING_MODE: &str = "data_dir_migrating_mode";

fn read_nonempty_str(val: &Value, key: &str) -> Option<String> {
    val.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn read_bool_opt(val: &Value, key: &str) -> Option<bool> {
    val.get(key).and_then(Value::as_bool)
}

fn read_u64_opt(val: &Value, keys: &[&str]) -> Option<u64> {
    for &k in keys {
        if let Some(n) = val.get(k).and_then(Value::as_u64) {
            return Some(n);
        }
    }
    None
}

/// 纯函数提取数据目录与自定义指针状态（同时兼容 general.getSettings 与 app.getSystemInfo）
pub(super) fn resolve_data_dir_display_info_from_values(
    general: Option<&Value>,
    system_info: &Value,
) -> DataDirDisplayInfo {
    let data_dir = general
        .and_then(|g| read_nonempty_str(g, "dataDirectory"))
        .or_else(|| read_nonempty_str(system_info, "dataDirectory"))
        .unwrap_or_else(|| "%LOCALAPPDATA%\\Tools3000".to_string());

    let default_data_dir = general
        .and_then(|g| read_nonempty_str(g, "defaultDataDirectory"))
        .or_else(|| read_nonempty_str(system_info, "defaultDataDirectory"))
        .unwrap_or_default();

    let is_portable = read_bool_opt(system_info, "isPortable")
        .or_else(|| read_bool_opt(system_info, "isPortableMode"))
        .or_else(|| general.and_then(|g| read_bool_opt(g, "isPortable")))
        .or_else(|| general.and_then(|g| read_bool_opt(g, "isPortableMode")))
        .unwrap_or(false);

    let is_custom_data_dir = if is_portable {
        false
    } else {
        general
            .and_then(|g| read_bool_opt(g, "isCustomDataDir"))
            .or_else(|| read_bool_opt(system_info, "isCustomDataDir"))
            .unwrap_or(false)
    };

    let custom_data_dir_fallback_active = if is_portable {
        false
    } else {
        general
            .and_then(|g| read_bool_opt(g, "customDataDirFallbackActive"))
            .or_else(|| read_bool_opt(system_info, "customDataDirFallbackActive"))
            .unwrap_or(false)
    };

    let configured_custom_data_dir = if is_portable {
        String::new()
    } else {
        general
            .and_then(|g| read_nonempty_str(g, "configuredCustomDataDirectory"))
            .or_else(|| read_nonempty_str(system_info, "configuredCustomDataDirectory"))
            .unwrap_or_default()
    };

    DataDirDisplayInfo {
        data_dir,
        default_data_dir,
        is_portable,
        is_custom_data_dir,
        custom_data_dir_fallback_active,
        configured_custom_data_dir,
    }
}

/// 将数据目录校验/迁移 reason 码映射为 16 语种本地化提示（零裸英文错误码泄漏）
pub(super) fn localize_data_dir_reason(
    reason: &str,
    fallback_msg: &str,
    required_bytes: u64,
    free_bytes: u64,
    is_migrate_phase: bool,
) -> String {
    let code = reason.trim().to_ascii_lowercase();
    match code.as_str() {
        "unc_network_path" | "unc_path" | "network_path" => {
            i18n::tr_zh_str("不支持网络共享路径 (UNC)，请选择本地磁盘上的文件夹")
        }
        "drive_root" | "root_directory" => {
            i18n::tr_zh_str("不能直接选择磁盘根目录，请新建或选择子文件夹")
        }
        "system_protected_dir" | "system_directory" | "protected_dir" => {
            i18n::tr_zh_str(
                "不能选择系统受保护目录（如 Windows、Program Files）、程序安装目录或用户主目录根路径，请选择独立文件夹（如 D:\\Tools3000Data）",
            )
        }
        "same_directory" | "same_dir" => {
            i18n::tr_zh_str("所选目录与当前数据目录相同，无需更改")
        }
        "inside_current_dir" | "subdir_of_current" => {
            i18n::tr_zh_str("目标目录不能位于当前数据目录内部，请选择独立位置")
        }
        "contains_current_dir" | "parent_of_current" => {
            i18n::tr_zh_str("目标目录不能包含当前数据目录，请选择独立位置")
        }
        "not_writable" | "access_denied" | "permission_denied" => {
            i18n::tr_zh_str("目标目录没有写入权限，请选择有读写权限的本地文件夹")
        }
        "insufficient_space" | "not_enough_space" => {
            if required_bytes > 0 && free_bytes > 0 {
                let req_str = format_bytes_human(required_bytes);
                let free_str = format_bytes_human(free_bytes);
                i18n::tr_zh_fmt_str(
                    "目标磁盘可用空间不足（需要 {{required}}，当前仅剩 {{free}}）",
                    &[("required", &req_str), ("free", &free_str)],
                )
            } else {
                i18n::tr_zh_str("目标磁盘可用空间不足，无法完整复制当前数据")
            }
        }
        "portable_mode_active" | "portable_mode" => {
            i18n::tr_zh_str("当前处于便携模式，无法更改安装版数据目录")
        }
        "migration_in_progress" | "already_migrating" => {
            i18n::tr_zh_str("已有数据目录迁移任务正在执行，请稍候")
        }
        "relative_path" | "not_absolute" | "invalid_path" | "empty_path" => {
            i18n::tr_zh_str("请选择有效的本地绝对目录路径")
        }
        "app_install_dir" | "inside_install_dir" => {
            i18n::tr_zh_str("不能选择 Tools3000 程序安装目录，请更换为独立的数据目录")
        }
        "reparse_or_symlink" | "untrusted_reparse" | "symlink_not_allowed" => {
            i18n::tr_zh_str("不支持指向敏感位置的符号链接或目录联接，请选择真实本地文件夹")
        }
        "helper_launch_failed" | "spawn_helper_failed" | "worker_spawn_failed" => {
            i18n::tr_zh_str("无法启动数据目录迁移辅助程序，原数据未受任何影响")
        }
        "target_not_found" | "drive_offline" | "path_unreachable" => {
            i18n::tr_zh_str("未找到目标目录或目标磁盘已离线，请确认路径可用")
        }
        _ => {
            let trimmed_msg = fallback_msg.trim();
            if !trimmed_msg.is_empty() {
                friendly_backend_error(trimmed_msg)
            } else if !code.is_empty() {
                friendly_backend_error(reason)
            } else if is_migrate_phase {
                i18n::tr_zh_str("启动数据目录切换失败，原数据 100% 保留不受影响")
            } else {
                i18n::tr_zh_str("目标目录不可用，请选择其他本地文件夹")
            }
        }
    }
}

fn ends_with_tools3000_data_segment(path: &str) -> bool {
    let trimmed = path.trim().trim_end_matches(['\\', '/']);
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .is_some_and(|seg| seg.eq_ignore_ascii_case("Tools3000Data"))
}

/// 纯函数解析 `system.browseDataDirTarget` / `system.inspectDataDirTarget` 响应
fn parse_data_dir_inspection_response(
    res: &Value,
    display: &DataDirDisplayInfo,
    is_reset_to_default: bool,
) -> DataDirInspectionOutcome {
    let cancelled = read_bool_opt(res, "cancelled")
        .or_else(|| read_bool_opt(res, "canceled"))
        .unwrap_or(false);
    let accepted_explicit_false = read_bool_opt(res, "accepted") == Some(false)
        && res.get("inspection").is_none()
        && res.get("ok").is_none()
        && res.get("success").is_none();
    if cancelled || accepted_explicit_false {
        return DataDirInspectionOutcome::Cancelled;
    }

    let insp = res
        .get("inspection")
        .filter(|v| v.is_object())
        .unwrap_or(res);

    let ok = read_bool_opt(insp, "ok")
        .or_else(|| read_bool_opt(insp, "success"))
        .or_else(|| read_bool_opt(res, "ok"))
        .or_else(|| read_bool_opt(res, "success"))
        .unwrap_or(false);

    const SPACE_SAFETY_MARGIN_BYTES: u64 = 64 * 1024 * 1024;
    let source_bytes_opt = read_u64_opt(
        insp,
        &[
            "sourceBytes",
            "estimatedBytes",
            "currentSizeBytes",
            "estimatedSizeBytes",
            "dataSizeBytes",
        ],
    );
    let required_bytes = read_u64_opt(insp, &["requiredBytes"]).unwrap_or_else(|| {
        source_bytes_opt
            .map(|src| src.saturating_add(src / 4).saturating_add(SPACE_SAFETY_MARGIN_BYTES))
            .unwrap_or(0)
    });
    let target_free_bytes = read_u64_opt(
        insp,
        &[
            "targetFreeBytes",
            "freeBytes",
            "driveFreeBytes",
            "availableBytes",
        ],
    )
    .unwrap_or(0);

    let has_existing_data = read_bool_opt(insp, "hasExistingData")
        .or_else(|| read_bool_opt(insp, "existingDataDetected"))
        .unwrap_or(false);
    let can_adopt = read_bool_opt(insp, "canAdopt").unwrap_or(has_existing_data);
    let can_migrate = read_bool_opt(insp, "canMigrate").unwrap_or(ok);

    let reason = read_nonempty_str(insp, "reason")
        .or_else(|| read_nonempty_str(insp, "errorCode"))
        .or_else(|| read_nonempty_str(insp, "error"))
        .or_else(|| read_nonempty_str(res, "reason"))
        .or_else(|| read_nonempty_str(res, "errorCode"))
        .or_else(|| read_nonempty_str(res, "error"))
        .unwrap_or_default();
    let reason_msg = read_nonempty_str(insp, "reasonMessage")
        .or_else(|| read_nonempty_str(insp, "errorMessage"))
        .or_else(|| read_nonempty_str(insp, "message"))
        .or_else(|| read_nonempty_str(res, "reasonMessage"))
        .or_else(|| read_nonempty_str(res, "errorMessage"))
        .unwrap_or_default();

    // 目标已有可接管数据时，即使磁盘空间不足以复制当前数据，仍允许用户打开弹窗直接接管已有数据
    let allow_adopt_only = !ok
        && !is_reset_to_default
        && has_existing_data
        && can_adopt
        && reason.eq_ignore_ascii_case("insufficient_space");

    if !ok && !allow_adopt_only {
        return DataDirInspectionOutcome::Error(localize_data_dir_reason(
            &reason,
            &reason_msg,
            required_bytes,
            target_free_bytes,
            false,
        ));
    }

    let current_dir = read_nonempty_str(insp, "currentDir")
        .or_else(|| read_nonempty_str(insp, "currentDataDir"))
        .or_else(|| read_nonempty_str(insp, "sourceDir"))
        .unwrap_or_else(|| display.data_dir.clone());

    let selected_dir = read_nonempty_str(insp, "rawTargetDir")
        .or_else(|| read_nonempty_str(insp, "selectedDir"))
        .or_else(|| read_nonempty_str(insp, "requestedTargetDir"))
        .or_else(|| read_nonempty_str(res, "selectedPath"))
        .or_else(|| read_nonempty_str(res, "path"))
        .or_else(|| {
            res.get("selectedPaths")
                .or_else(|| res.get("paths"))
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
        })
        .unwrap_or_default();

    let default_data_dir = read_nonempty_str(insp, "defaultDataDir")
        .or_else(|| read_nonempty_str(insp, "defaultDataDirectory"))
        .unwrap_or_else(|| display.default_data_dir.clone());

    let effective_target_dir = read_nonempty_str(insp, "effectiveTargetDir")
        .or_else(|| read_nonempty_str(insp, "targetDir"))
        .or_else(|| read_nonempty_str(insp, "targetPath"))
        .unwrap_or_else(|| {
            if is_reset_to_default && !default_data_dir.is_empty() {
                default_data_dir.clone()
            } else {
                selected_dir.clone()
            }
        });

    let adopt_dir = read_nonempty_str(insp, "adoptDir")
        .or_else(|| read_nonempty_str(insp, "existingDataDir"))
        .unwrap_or_else(|| {
            if !selected_dir.is_empty() {
                selected_dir.clone()
            } else {
                effective_target_dir.clone()
            }
        });

    let auto_appended_subdir = read_bool_opt(insp, "requiresSubdir")
        .or_else(|| read_bool_opt(insp, "autoAppendedSubdir"))
        .or_else(|| read_bool_opt(insp, "autoCreatedSubdir"))
        .or_else(|| read_bool_opt(insp, "createdTools3000Subdir"))
        .or_else(|| read_bool_opt(insp, "usedTools3000Subfolder"))
        .unwrap_or_else(|| {
            !is_reset_to_default
                && !has_existing_data
                && !selected_dir.is_empty()
                && !effective_target_dir.is_empty()
                && !selected_dir.eq_ignore_ascii_case(&effective_target_dir)
                && ends_with_tools3000_data_segment(&effective_target_dir)
        });

    DataDirInspectionOutcome::Ready(DataDirMigrationModalState {
        is_reset_to_default,
        fallback_active: display.custom_data_dir_fallback_active,
        current_dir,
        selected_dir,
        effective_target_dir,
        default_data_dir,
        adopt_dir,
        auto_appended_subdir,
        has_existing_data,
        can_migrate: ok && can_migrate,
        estimated_bytes: source_bytes_opt.unwrap_or(0),
        has_estimated_bytes: source_bytes_opt.is_some(),
        target_free_bytes,
        last_error: if allow_adopt_only {
            Some(localize_data_dir_reason(
                &reason,
                &reason_msg,
                required_bytes,
                target_free_bytes,
                false,
            ))
        } else {
            None
        },
    })
}

impl SettingsAppView {
    pub(in crate::views::settings_view) fn resolve_data_dir_display_info(
        &self,
    ) -> DataDirDisplayInfo {
        resolve_data_dir_display_info_from_values(self.domains.get("general"), &self.system_info)
    }

    pub(in crate::views::settings_view) fn consume_data_dir_rpc_results(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let display = self.resolve_data_dir_display_info();

        if let Some(res) = self.domains.remove(DOMAIN_KEY_BROWSE_RES) {
            self.ui_flags.insert(FLAG_BROWSING.into(), false);
            match parse_data_dir_inspection_response(&res, &display, false) {
                DataDirInspectionOutcome::Cancelled => {}
                DataDirInspectionOutcome::Error(msg) => {
                    self.toast_text = Some((msg, true));
                }
                DataDirInspectionOutcome::Ready(state) => {
                    self.ui_flags.insert(FLAG_DATA_DIR_MIGRATING.into(), false);
                    self.ui_strings.remove(STR_MIGRATING_MODE);
                    self.active_modal = Some(ActiveModal::DataDirMigration(state));
                }
            }
        }

        if let Some(res) = self.domains.remove(DOMAIN_KEY_RESET_INSPECT_RES) {
            self.ui_flags.insert(FLAG_INSPECTING_RESET.into(), false);
            match parse_data_dir_inspection_response(&res, &display, true) {
                DataDirInspectionOutcome::Cancelled => {}
                DataDirInspectionOutcome::Error(msg) => {
                    self.toast_text = Some((msg, true));
                }
                DataDirInspectionOutcome::Ready(state) => {
                    self.ui_flags.insert(FLAG_DATA_DIR_MIGRATING.into(), false);
                    self.ui_strings.remove(STR_MIGRATING_MODE);
                    self.active_modal = Some(ActiveModal::DataDirMigration(state));
                }
            }
        }

        if let Some(res) = self.domains.remove(DOMAIN_KEY_MIGRATE_RES) {
            self.ui_flags.insert(FLAG_DATA_DIR_MIGRATING.into(), false);
            let mode = self
                .ui_strings
                .remove(STR_MIGRATING_MODE)
                .unwrap_or_else(|| "migrate".to_string());
            let ok = read_bool_opt(&res, "success")
                .or_else(|| read_bool_opt(&res, "ok"))
                .unwrap_or(false);
            if ok {
                self.active_modal = None;
                let toast = match mode.as_str() {
                    "adopt" => i18n::tr_zh_str("已启动数据目录接管，Tools3000 将在切换后自动重启"),
                    "reset_default" => {
                        i18n::tr_zh_str("已启动默认目录恢复，Tools3000 将在完成校验后自动重启")
                    }
                    _ => i18n::tr_zh_str("已启动数据目录迁移，Tools3000 将在完成校验后自动重启"),
                };
                self.toast_text = Some((toast, false));
                self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
                self.fetch_rpc_into("_system_info", "app.getSystemInfo", json!({}), cx);
            } else {
                let reason = read_nonempty_str(&res, "reason")
                    .or_else(|| read_nonempty_str(&res, "errorCode"))
                    .or_else(|| read_nonempty_str(&res, "error"))
                    .unwrap_or_default();
                let reason_msg = read_nonempty_str(&res, "reasonMessage")
                    .or_else(|| read_nonempty_str(&res, "errorMessage"))
                    .or_else(|| read_nonempty_str(&res, "message"))
                    .unwrap_or_default();
                let req_bytes = read_u64_opt(&res, &["requiredBytes", "estimatedBytes"]).unwrap_or(0);
                let free_bytes = read_u64_opt(&res, &["targetFreeBytes", "freeBytes"]).unwrap_or(0);
                let localized =
                    localize_data_dir_reason(&reason, &reason_msg, req_bytes, free_bytes, true);
                self.toast_text = Some((localized.clone(), true));
                if let Some(ActiveModal::DataDirMigration(ref mut state)) = self.active_modal {
                    state.last_error = Some(localized);
                }
            }
        }
    }

    fn show_offline_preview_toast(&mut self, cx: &mut Context<Self>) {
        self.toast_text = Some((
            i18n::t_or_str(
                "",
                "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以执行此联机操作",
                "Standalone preview mode. Open via Tools3000.exe to run live host actions.",
            ),
            true,
        ));
        cx.notify();
    }

    fn trigger_browse_data_dir_target(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.show_offline_preview_toast(cx);
            return;
        }
        if self.ui_flags.get(FLAG_BROWSING).copied().unwrap_or(false)
            || self.ui_flags.get(FLAG_DATA_DIR_MIGRATING).copied().unwrap_or(false)
        {
            return;
        }
        self.ui_flags.insert(FLAG_BROWSING.into(), true);
        self.fetch_rpc_into(
            DOMAIN_KEY_BROWSE_RES,
            "system.browseDataDirTarget",
            json!({}),
            cx,
        );
        cx.notify();
    }

    fn trigger_inspect_reset_data_dir(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.show_offline_preview_toast(cx);
            return;
        }
        if self
            .ui_flags
            .get(FLAG_INSPECTING_RESET)
            .copied()
            .unwrap_or(false)
            || self.ui_flags.get(FLAG_DATA_DIR_MIGRATING).copied().unwrap_or(false)
        {
            return;
        }
        self.ui_flags.insert(FLAG_INSPECTING_RESET.into(), true);
        self.fetch_rpc_into(
            DOMAIN_KEY_RESET_INSPECT_RES,
            "system.inspectDataDirTarget",
            json!({ "resetToDefault": true }),
            cx,
        );
        cx.notify();
    }

    fn trigger_execute_data_dir_migration(
        &mut self,
        target_path: String,
        mode: &'static str,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            self.show_offline_preview_toast(cx);
            return;
        }
        if self
            .ui_flags
            .get(FLAG_DATA_DIR_MIGRATING)
            .copied()
            .unwrap_or(false)
        {
            return;
        }
        if let Some(ActiveModal::DataDirMigration(ref mut st)) = self.active_modal {
            st.last_error = None;
        }
        self.ui_flags.insert(FLAG_DATA_DIR_MIGRATING.into(), true);
        self.ui_strings
            .insert(STR_MIGRATING_MODE.into(), mode.to_string());
        self.fetch_rpc_into(
            DOMAIN_KEY_MIGRATE_RES,
            "system.migrateDataDir",
            json!({
                "targetPath": target_path,
                "mode": mode,
            }),
            cx,
        );
        cx.notify();
    }

    /// 常规页「运行环境与数据目录」卡片标题旁的状态胶囊组（含标准/便携/自定义/离线回退）
    pub(in crate::views::settings_view) fn render_data_dir_mode_pills(
        &self,
        pal: GpuiPalette,
        info: &DataDirDisplayInfo,
    ) -> impl IntoElement {
        h_dir()
            .gap(px(6.0))
            .items_center()
            .flex_wrap()
            .child(status_pill(
                if info.is_portable {
                    pal.accent
                } else {
                    pal.success
                },
                if info.is_portable {
                    i18n::tr_zh_str("便携模式")
                } else {
                    i18n::tr_zh_str("标准安装模式")
                },
                pal,
            ))
            .when(!info.is_portable && info.is_custom_data_dir, |row| {
                row.child(status_pill(
                    pal.accent,
                    i18n::tr_zh_str("自定义目录"),
                    pal,
                ))
            })
            .when(
                !info.is_portable && info.custom_data_dir_fallback_active,
                |row| {
                    row.child(status_pill(
                        pal.warning,
                        i18n::tr_zh_str("自定义目录离线 · 已临时回退默认"),
                        pal,
                    ))
                },
            )
    }

    /// 常规页「运行环境与数据目录」卡片的数据目录展示与操作区（打开 / 更改目录 / 恢复默认 + 离线提醒）
    pub(in crate::views::settings_view) fn render_data_dir_controls_section(
        &self,
        pal: GpuiPalette,
        info: &DataDirDisplayInfo,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let browsing = self.ui_flags.get(FLAG_BROWSING).copied().unwrap_or(false);
        let inspecting_reset = self
            .ui_flags
            .get(FLAG_INSPECTING_RESET)
            .copied()
            .unwrap_or(false);
        let migrating = self
            .ui_flags
            .get(FLAG_DATA_DIR_MIGRATING)
            .copied()
            .unwrap_or(false);
        let any_busy = browsing || inspecting_reset || migrating;
        let open_dir_path = info.data_dir.clone();
        let show_change = !info.is_portable;
        let show_reset =
            !info.is_portable && (info.is_custom_data_dir || info.custom_data_dir_fallback_active);
        let show_offline_banner = !info.is_portable
            && info.custom_data_dir_fallback_active
            && !info.configured_custom_data_dir.is_empty();

        v_flex()
            .w_full()
            .gap(px(8.0))
            .child(
                h_dir()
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
                            .child(lucide_svg("hard-drive", 14.0).text_color(pal.text_muted))
                            .child(
                                truncated_text_with_tooltip(
                                    "gen-datadir-text",
                                    i18n::tr_zh_fmt_str(
                                        "配置与数据目录：{{data_dir}}",
                                        &[("data_dir", &info.data_dir)],
                                    ),
                                    12.2,
                                    FontWeight::MEDIUM,
                                    pal.text_secondary,
                                )
                                .flex_1(),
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
                                    "gen-open-datadir",
                                    i18n::tr_zh_str("打开数据目录"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action(
                                        "system.openFolder",
                                        json!({ "path": open_dir_path }),
                                        i18n::tr_zh_str("已打开 Tools3000 配置与数据目录"),
                                        cx,
                                    );
                                })),
                            )
                            .when(show_change, |row| {
                                row.child(
                                    std_button(
                                        "gen-change-datadir",
                                        i18n::tr_zh_str("更改目录"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("folder-input"))
                                    .loading(browsing)
                                    .disabled(any_busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_browse_data_dir_target(cx);
                                    })),
                                )
                            })
                            .when(show_reset, |row| {
                                row.child(
                                    std_button(
                                        "gen-reset-datadir",
                                        i18n::tr_zh_str("恢复默认"),
                                        BTN_H_COMPACT,
                                    )
                                    .ghost()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .loading(inspecting_reset)
                                    .disabled(any_busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_inspect_reset_data_dir(cx);
                                    })),
                                )
                            }),
                    ),
            )
            .when(show_offline_banner, |col| {
                col.child(
                    h_dir()
                        .w_full()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0xD97706, if pal.dark { 0x24 } else { 0x14 }))
                        .border_1()
                        .border_color(hex_alpha(0xD97706, if pal.dark { 0x5C } else { 0x48 }))
                        .items_start()
                        .gap(px(8.0))
                        .child(
                            lucide_svg("circle-alert", 14.0)
                                .mt(px(2.0))
                                .text_color(pal.warning),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(crate::typography::spx(17.5))
                                .text_color(pal.text_secondary)
                                .child(i18n::tr_zh_fmt_str(
                                    "已配置的自定义目录当前不可访问（{{path}}），已临时使用默认目录。恢复磁盘连接后重启可自动恢复，或点击「恢复默认」/「更改目录」。",
                                    &[("path", &info.configured_custom_data_dir)],
                                )),
                        ),
                )
            })
    }

    /// 渲染数据目录迁移/接管/恢复默认确认模态窗 (`ActiveModal::DataDirMigration`)
    pub(super) fn render_data_dir_migration_modal(
        &mut self,
        state: DataDirMigrationModalState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let migrating = self
            .ui_flags
            .get(FLAG_DATA_DIR_MIGRATING)
            .copied()
            .unwrap_or(false);
        let migrating_mode = self
            .ui_strings
            .get(STR_MIGRATING_MODE)
            .cloned()
            .unwrap_or_default();

        let title = if state.is_reset_to_default {
            i18n::tr_zh_str("恢复默认数据目录")
        } else if state.has_existing_data {
            i18n::tr_zh_str("发现已有 Tools3000 数据")
        } else {
            i18n::tr_zh_str("确认更改数据目录")
        };

        let subtitle = if state.is_reset_to_default {
            i18n::tr_zh_str("将配置、索引缓存与本地数据切回 Windows 标准目录")
        } else {
            i18n::tr_zh_str("核对当前目录与目标位置后，一键安全搬迁并自动重启")
        };

        let target_label = if state.is_reset_to_default {
            i18n::tr_zh_str("默认目标目录")
        } else {
            i18n::tr_zh_str("目标数据目录")
        };

        let header_icon = if state.is_reset_to_default {
            "rotate-ccw"
        } else if state.has_existing_data {
            "circle-alert"
        } else {
            "folder-input"
        };

        let target_for_reset = if !state.default_data_dir.is_empty() {
            state.default_data_dir.clone()
        } else {
            state.effective_target_dir.clone()
        };
        let target_for_migrate = state.effective_target_dir.clone();
        let target_for_adopt = if !state.adopt_dir.is_empty() {
            state.adopt_dir.clone()
        } else {
            state.effective_target_dir.clone()
        };
        let display_target_path = if state.is_reset_to_default {
            target_for_reset.clone()
        } else {
            state.effective_target_dir.clone()
        };

        let size_badge = if state.has_estimated_bytes {
            Some(i18n::tr_zh_fmt_str(
                "预计占用 {{size}}",
                &[("size", &format_bytes_human(state.estimated_bytes))],
            ))
        } else {
            None
        };
        let free_badge = if state.target_free_bytes > 0 {
            Some(i18n::tr_zh_fmt_str(
                "目标盘剩余 {{free}}",
                &[("free", &format_bytes_human(state.target_free_bytes))],
            ))
        } else {
            None
        };

        let show_existing_callout = !state.is_reset_to_default && state.has_existing_data;
        let show_auto_subdir_badge = !state.is_reset_to_default && state.auto_appended_subdir;
        let show_fallback_reset_note = state.is_reset_to_default && state.fallback_active;

        let existing_desc = if !target_for_adopt.is_empty()
            && !target_for_adopt.eq_ignore_ascii_case(&target_for_migrate)
        {
            i18n::tr_zh_fmt_str(
                "可直接接管 {{adoptDir}} 中的已有配置与记录（适合重装系统后恢复）；也可在 {{migrateDir}} 新建独立子目录并搬迁当前数据。",
                &[
                    ("adoptDir", &target_for_adopt),
                    ("migrateDir", &target_for_migrate),
                ],
            )
        } else {
            i18n::tr_zh_str(
                "可直接接管该目录中的已有配置与记录（适合重装系统后恢复），或新建独立子目录并搬迁当前数据。",
            )
        };

        let mono_font = resolved_mono_font_family(cx);

        v_flex()
            .w_full()
            .p(px(20.0))
            .gap(px(14.0))
            // ── 1. 顶部标题区 ──
            .child(
                h_dir()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .size(px(34.0))
                                    .flex_shrink_0()
                                    .rounded(px(8.0))
                                    .bg(if state.has_existing_data && !state.is_reset_to_default {
                                        hex_alpha(0xD97706, if pal.dark { 0x2E } else { 0x1E })
                                    } else {
                                        pal.accent_soft
                                    })
                                    .border_1()
                                    .border_color(
                                        if state.has_existing_data && !state.is_reset_to_default {
                                            hex_alpha(0xD97706, if pal.dark { 0x66 } else { 0x4D })
                                        } else {
                                            pal.accent_border
                                        },
                                    )
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg(header_icon, 17.0).text_color(
                                        if state.has_existing_data && !state.is_reset_to_default {
                                            pal.warning
                                        } else {
                                            pal.accent_text
                                        },
                                    )),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_TITLE,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(subtitle),
                                    ),
                            ),
                    )
                    .child(
                        icon_button(
                            "datadir-modal-close",
                            "x",
                            i18n::t_or("common.close", "关闭", "Close"),
                            BTN_H_COMPACT,
                        )
                        .disabled(migrating)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this
                                .ui_flags
                                .get(FLAG_DATA_DIR_MIGRATING)
                                .copied()
                                .unwrap_or(false)
                            {
                                this.active_modal = None;
                                cx.notify();
                            }
                        })),
                    ),
            )
            // ── 2. 源目录 -> 目标目录对比卡片 ──
            .child(
                v_flex()
                    .w_full()
                    .gap(px(7.0))
                    // 源目录卡
                    .child(
                        v_flex()
                            .w_full()
                            .p(px(12.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .gap(px(6.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("当前数据目录")),
                                    )
                                    .when_some(size_badge, |row, badge| {
                                        row.child(status_pill(pal.text_secondary, badge, pal))
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_BODY,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(ltr_isolate(&state.current_dir)),
                            ),
                    )
                    // 居中向下迁移箭头
                    .child(
                        h_dir()
                            .w_full()
                            .justify_center()
                            .child(lucide_svg("arrow-down", 15.0).text_color(pal.text_muted)),
                    )
                    // 目标目录卡
                    .child(
                        v_flex()
                            .w_full()
                            .p(px(12.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.accent_border)
                            .gap(px(6.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child(target_label),
                                    )
                                    .when_some(free_badge, |row, badge| {
                                        row.child(status_pill(pal.success, badge, pal))
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .font_family(mono_font)
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_BODY,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(ltr_isolate(&display_target_path)),
                            )
                            .when(show_auto_subdir_badge, |col| {
                                col.child(
                                    h_dir()
                                        .mt(px(3.0))
                                        .w_full()
                                        .px(px(9.0))
                                        .py(px(6.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent_border)
                                        .items_start()
                                        .gap(px(7.0))
                                        .child(
                                            lucide_svg("shield-check", 13.5)
                                                .mt(px(2.0))
                                                .text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .line_height(crate::typography::spx(17.5))
                                                .text_color(pal.accent_text)
                                                .child(i18n::tr_zh_str(
                                                    "检测到所选文件夹内已有其他文件，已自动新建专属子目录 Tools3000Data，避免与无关文件混放。",
                                                )),
                                        ),
                                )
                            }),
                    ),
            )
            // ── 3. 目标已有数据决策提示（仅 hasExistingData == true）──
            .when(show_existing_callout, |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .p(px(11.0))
                        .rounded(px(R_CARD))
                        .bg(hex_alpha(0xD97706, if pal.dark { 0x21 } else { 0x12 }))
                        .border_1()
                        .border_color(hex_alpha(0xD97706, if pal.dark { 0x5C } else { 0x48 }))
                        .gap(px(4.0))
                        .child(
                            h_dir()
                                .items_center()
                                .gap(px(7.0))
                                .child(lucide_svg("circle-alert", 14.5).text_color(pal.warning))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_BODY,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(i18n::tr_zh_str("目标位置已包含 Tools3000 历史数据")),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(crate::typography::spx(18.0))
                                .text_color(pal.text_secondary)
                                .child(existing_desc),
                        ),
                )
            })
            // ── 4. 离线回退恢复默认补充说明 ──
            .when(show_fallback_reset_note, |col| {
                col.child(
                    h_dir()
                        .w_full()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                        .items_start()
                        .gap(px(8.0))
                        .child(lucide_svg("info", 14.5).mt(px(2.0)).text_color(pal.accent_text))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(crate::typography::spx(18.0))
                                .text_color(pal.text_secondary)
                                .child(i18n::tr_zh_str(
                                    "当前自定义目录处于离线状态，确认后将清除离线指针并永久恢复使用 Windows 默认数据目录。",
                                )),
                        ),
                )
            })
            // ── 5. 冷静安全保障说明 ──
            .child(
                h_dir()
                    .w_full()
                    .p(px(11.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.wash)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_start()
                    .gap(px(8.0))
                    .child(
                        lucide_svg("shield-check", 15.0)
                            .mt(px(2.0))
                            .text_color(pal.success),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(crate::typography::spx(18.0))
                            .text_color(pal.text_secondary)
                            .child(i18n::tr_zh_str(
                                "将自动安全关闭正在运行的服务与宿主、复制并校验全部数据、切换路径后自动重启 Tools3000；若中途异常原数据 100% 保留不受影响。",
                            )),
                    ),
            )
            // ── 6. 迁移失败内联错误反馈 ──
            .when_some(state.last_error, |col, err_msg| {
                col.child(
                    h_dir()
                        .w_full()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0xDC2626, if pal.dark { 0x29 } else { 0x14 }))
                        .border_1()
                        .border_color(hex_alpha(0xDC2626, if pal.dark { 0x6B } else { 0x4D }))
                        .items_start()
                        .gap(px(8.0))
                        .child(
                            lucide_svg("circle-alert", 14.5)
                                .mt(px(2.0))
                                .text_color(pal.danger),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(crate::typography::spx(18.0))
                                .text_color(pal.danger)
                                .child(err_msg),
                        ),
                )
            })
            // ── 7. 底部行动栏（加载态自动阻断重复点击）──
            .child(
                h_dir()
                    .pt(px(4.0))
                    .w_full()
                    .justify_end()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        std_button(
                            "datadir-modal-cancel",
                            i18n::t_or("common.cancel", "取消", "Cancel"),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .disabled(migrating)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this
                                .ui_flags
                                .get(FLAG_DATA_DIR_MIGRATING)
                                .copied()
                                .unwrap_or(false)
                            {
                                this.active_modal = None;
                                cx.notify();
                            }
                        })),
                    )
                    .when(state.is_reset_to_default, |row| {
                        let target = target_for_reset.clone();
                        row.child(
                            std_button(
                                "datadir-modal-reset-confirm",
                                i18n::tr_zh_str("确认恢复默认并重启"),
                                BTN_H_STANDARD,
                            )
                            .primary()
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .loading(migrating && migrating_mode == "reset_default")
                            .disabled(migrating)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.trigger_execute_data_dir_migration(
                                    target.clone(),
                                    "reset_default",
                                    cx,
                                );
                            })),
                        )
                    })
                    .when(!state.is_reset_to_default && state.has_existing_data, |row| {
                        let mig_target = target_for_migrate.clone();
                        let adopt_target = target_for_adopt.clone();
                        row.child(
                            std_button(
                                "datadir-modal-migrate-new-subdir",
                                i18n::tr_zh_str("新建子目录并搬迁当前数据"),
                                BTN_H_STANDARD,
                            )
                            .outline()
                            .icon(t3k_btn_icon("folder-plus"))
                            .loading(migrating && migrating_mode == "migrate")
                            .disabled(migrating || !state.can_migrate)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.trigger_execute_data_dir_migration(
                                    mig_target.clone(),
                                    "migrate",
                                    cx,
                                );
                            })),
                        )
                        .child(
                            std_button(
                                "datadir-modal-adopt-existing",
                                i18n::tr_zh_str("直接接管已有数据（推荐重装恢复）"),
                                BTN_H_STANDARD,
                            )
                            .primary()
                            .icon(t3k_btn_icon("check-circle-2"))
                            .loading(migrating && migrating_mode == "adopt")
                            .disabled(migrating)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.trigger_execute_data_dir_migration(
                                    adopt_target.clone(),
                                    "adopt",
                                    cx,
                                );
                            })),
                        )
                    })
                    .when(!state.is_reset_to_default && !state.has_existing_data, |row| {
                        let mig_target = target_for_migrate.clone();
                        row.child(
                            std_button(
                                "datadir-modal-migrate-confirm",
                                i18n::tr_zh_str("确认搬迁并重启"),
                                BTN_H_STANDARD,
                            )
                            .primary()
                            .icon(t3k_btn_icon("folder-input"))
                            .loading(migrating && migrating_mode == "migrate")
                            .disabled(migrating)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.trigger_execute_data_dir_migration(
                                    mig_target.clone(),
                                    "migrate",
                                    cx,
                                );
                            })),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_info_handles_defaults_custom_fallback_and_portable_override() {
        // 1. 缺省旧后端响应安全回退
        let fallback_default = resolve_data_dir_display_info_from_values(None, &json!({}));
        assert_eq!(fallback_default.data_dir, "%LOCALAPPDATA%\\Tools3000");
        assert!(!fallback_default.is_portable);
        assert!(!fallback_default.is_custom_data_dir);
        assert!(!fallback_default.custom_data_dir_fallback_active);
        assert!(fallback_default.configured_custom_data_dir.is_empty());

        // 2. 标准安装 + 自定义目录激活
        let custom_gen = json!({
            "dataDirectory": "D:\\Tools3000Data",
            "defaultDataDirectory": "C:\\Users\\demo\\AppData\\Local\\Tools3000",
            "isPortableMode": false,
            "isCustomDataDir": true,
            "customDataDirFallbackActive": false,
            "configuredCustomDataDirectory": "D:\\Tools3000Data"
        });
        let custom_info =
            resolve_data_dir_display_info_from_values(Some(&custom_gen), &json!({}));
        assert_eq!(custom_info.data_dir, "D:\\Tools3000Data");
        assert_eq!(
            custom_info.default_data_dir,
            "C:\\Users\\demo\\AppData\\Local\\Tools3000"
        );
        assert!(!custom_info.is_portable);
        assert!(custom_info.is_custom_data_dir);
        assert!(!custom_info.custom_data_dir_fallback_active);

        // 3. 便携模式压制自定义目录与离线回退标记
        let port_gen = json!({
            "dataDirectory": "E:\\Portable\\data",
            "isPortable": true,
            "isCustomDataDir": true,
            "customDataDirFallbackActive": true,
            "configuredCustomDataDirectory": "D:\\OldCustom"
        });
        let port_info = resolve_data_dir_display_info_from_values(Some(&port_gen), &json!({}));
        assert!(port_info.is_portable);
        assert!(!port_info.is_custom_data_dir);
        assert!(!port_info.custom_data_dir_fallback_active);
        assert!(port_info.configured_custom_data_dir.is_empty());
    }

    #[test]
    fn parse_inspection_response_covers_cancel_errors_existing_data_and_reset_mode() {
        let base_display = DataDirDisplayInfo {
            data_dir: "C:\\Users\\demo\\AppData\\Local\\Tools3000".into(),
            default_data_dir: "C:\\Users\\demo\\AppData\\Local\\Tools3000".into(),
            is_portable: false,
            is_custom_data_dir: false,
            custom_data_dir_fallback_active: false,
            configured_custom_data_dir: String::new(),
        };

        // 1. 用户取消目录选择框
        assert_eq!(
            parse_data_dir_inspection_response(&json!({ "cancelled": true }), &base_display, false),
            DataDirInspectionOutcome::Cancelled
        );

        // 2. 拒绝原因映射（含空间不足明细）
        let err_unc = parse_data_dir_inspection_response(
            &json!({
                "cancelled": false,
                "inspection": { "ok": false, "reason": "unc_network_path" }
            }),
            &base_display,
            false,
        );
        match err_unc {
            DataDirInspectionOutcome::Error(msg) => assert!(msg.contains("UNC")),
            other => panic!("expected Error, got {other:?}"),
        }

        let err_space = parse_data_dir_inspection_response(
            &json!({
                "cancelled": false,
                "inspection": {
                    "ok": false,
                    "reason": "insufficient_space",
                    "requiredBytes": 524_288_000u64,
                    "targetFreeBytes": 104_857_600u64
                }
            }),
            &base_display,
            false,
        );
        match err_space {
            DataDirInspectionOutcome::Error(msg) => {
                assert!(msg.contains("500.0 MB"));
                assert!(msg.contains("100.0 MB"));
            }
            other => panic!("expected Error, got {other:?}"),
        }

        // 3. 目标存在历史数据（精确对齐 C++ inspectResultToJson 契约字段）
        let existing = parse_data_dir_inspection_response(
            &json!({
                "success": true,
                "cancelled": false,
                "path": "D:\\Backups",
                "inspection": {
                    "ok": true,
                    "currentDir": "C:\\Users\\demo\\AppData\\Local\\Tools3000",
                    "rawTargetDir": "D:\\Backups",
                    "effectiveTargetDir": "D:\\Backups\\Tools3000Data",
                    "adoptDir": "D:\\Backups",
                    "hasExistingData": true,
                    "requiresSubdir": false,
                    "canAdopt": true,
                    "canMigrate": true,
                    "sourceBytes": 134_637_158u64,
                    "targetFreeBytes": 107_374_182_400u64
                }
            }),
            &base_display,
            false,
        );
        match existing {
            DataDirInspectionOutcome::Ready(st) => {
                assert!(!st.is_reset_to_default);
                assert!(st.has_existing_data);
                assert!(!st.auto_appended_subdir);
                assert!(st.can_migrate);
                assert_eq!(st.adopt_dir, "D:\\Backups");
                assert_eq!(st.effective_target_dir, "D:\\Backups\\Tools3000Data");
                assert_eq!(st.estimated_bytes, 134_637_158);
                assert!(st.has_estimated_bytes);
                assert_eq!(st.target_free_bytes, 107_374_182_400);
            }
            other => panic!("expected Ready, got {other:?}"),
        }

        // 3b. 目标非空且包含无关文件（requiresSubdir == true）
        let auto_sub = parse_data_dir_inspection_response(
            &json!({
                "success": true,
                "cancelled": false,
                "path": "D:\\Documents",
                "inspection": {
                    "ok": true,
                    "currentDir": "C:\\Users\\demo\\AppData\\Local\\Tools3000",
                    "rawTargetDir": "D:\\Documents",
                    "effectiveTargetDir": "D:\\Documents\\Tools3000Data",
                    "adoptDir": "",
                    "hasExistingData": false,
                    "requiresSubdir": true,
                    "canAdopt": false,
                    "canMigrate": true,
                    "sourceBytes": 50_000_000u64,
                    "targetFreeBytes": 80_000_000_000u64
                }
            }),
            &base_display,
            false,
        );
        match auto_sub {
            DataDirInspectionOutcome::Ready(st) => {
                assert!(st.auto_appended_subdir);
                assert!(!st.has_existing_data);
                assert!(st.can_migrate);
            }
            other => panic!("expected Ready, got {other:?}"),
        }

        // 3c. 磁盘空间不足但目标已有可接管数据时，仍放行弹窗用于直接接管（禁用搬迁）
        let adopt_only = parse_data_dir_inspection_response(
            &json!({
                "success": true,
                "cancelled": false,
                "path": "D:\\OldData",
                "inspection": {
                    "ok": false,
                    "reason": "insufficient_space",
                    "currentDir": "C:\\Users\\demo\\AppData\\Local\\Tools3000",
                    "rawTargetDir": "D:\\OldData",
                    "effectiveTargetDir": "D:\\OldData\\Tools3000Data",
                    "adoptDir": "D:\\OldData",
                    "hasExistingData": true,
                    "requiresSubdir": false,
                    "canAdopt": true,
                    "canMigrate": false,
                    "sourceBytes": 524_288_000u64,
                    "targetFreeBytes": 10_485_760u64
                }
            }),
            &base_display,
            false,
        );
        match adopt_only {
            DataDirInspectionOutcome::Ready(st) => {
                assert!(st.has_existing_data);
                assert!(!st.can_migrate);
                assert!(st.last_error.is_some());
            }
            other => panic!("expected Ready adopt-only, got {other:?}"),
        }

        // 4. 恢复默认模式
        let custom_display = DataDirDisplayInfo {
            data_dir: "D:\\Tools3000Data".into(),
            default_data_dir: "C:\\Users\\demo\\AppData\\Local\\Tools3000".into(),
            is_portable: false,
            is_custom_data_dir: true,
            custom_data_dir_fallback_active: false,
            configured_custom_data_dir: "D:\\Tools3000Data".into(),
        };
        let reset = parse_data_dir_inspection_response(
            &json!({
                "ok": true,
                "currentDir": "D:\\Tools3000Data",
                "effectiveTargetDir": "C:\\Users\\demo\\AppData\\Local\\Tools3000",
                "estimatedBytes": 42_000_000u64,
                "targetFreeBytes": 50_000_000_000u64
            }),
            &custom_display,
            true,
        );
        match reset {
            DataDirInspectionOutcome::Ready(st) => {
                assert!(st.is_reset_to_default);
                assert_eq!(
                    st.effective_target_dir,
                    "C:\\Users\\demo\\AppData\\Local\\Tools3000"
                );
                assert_eq!(
                    st.default_data_dir,
                    "C:\\Users\\demo\\AppData\\Local\\Tools3000"
                );
            }
            other => panic!("expected Ready, got {other:?}"),
        }
    }

    #[test]
    fn reason_mapper_covers_all_known_codes_without_emoji() {
        let codes = [
            "unc_network_path",
            "drive_root",
            "system_protected_dir",
            "same_directory",
            "inside_current_dir",
            "contains_current_dir",
            "not_writable",
            "insufficient_space",
            "portable_mode_active",
            "portable_mode",
            "migration_in_progress",
            "relative_path",
            "not_absolute",
            "app_install_dir",
            "reparse_or_symlink",
            "untrusted_reparse",
            "helper_launch_failed",
            "worker_spawn_failed",
            "target_not_found",
        ];
        for code in codes {
            let msg = localize_data_dir_reason(code, "", 0, 0, false);
            assert!(!msg.trim().is_empty(), "empty message for reason {code}");
            assert_ne!(msg, code, "raw reason code leaked for {code}");
        }
        let protected = localize_data_dir_reason("system_protected_dir", "", 0, 0, false);
        assert!(
            (protected.contains("程序安装目录") && protected.contains("用户主目录根路径"))
                || (protected.contains("installation directory")
                    && protected.contains("user profile root")),
            "system_protected_dir message must mention install dir and user profile root, got: {protected}"
        );
    }
}
