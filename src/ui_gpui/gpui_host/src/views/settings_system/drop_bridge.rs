// ─────────────────────────────────────────────────────────────────────────────
// settings_system/drop_bridge.rs — 设置中心管理员 UIPI 穿透文件拖放统一路由
//
// 职责：
//   1. 将来自 Win32 UIPI 穿透桥（WM_DROPFILES）的外部文件列表按当前弹窗与页面分发至
//      对应页面的单源处理方法，与 GPUI 原生 OLE `.on_drop::<ExternalPaths>` 共享 100% 同一路径；
//   2. 保持 settings_view.rs 精简高内聚（严守单文件行数棘轮）。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    /// 管理员提权态 UIPI 穿透文件拖放统一路由（与各页面原生 `.on_drop::<ExternalPaths>` 100% 共享同一处理逻辑）
    pub(in crate::views::settings_view) fn handle_elevated_dropped_paths(
        &mut self,
        paths: &[std::path::PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        // 1. 优先路由至打开中的反馈弹窗多媒体托盘（支持截图与 GIF/WebP/MP4/WebM 短录屏）
        if matches!(self.modal_feedback.active_modal, Some(ActiveModal::Feedback)) {
            self.handle_feedback_dropped_paths(paths, cx);
            return;
        }
        // 2. 按当前活动设置页精准分发
        let find_backup_pkg = || {
            paths.iter().find(|p| {
                let lower = p.to_string_lossy().to_ascii_lowercase();
                lower.ends_with(".t3kpack") || lower.ends_with(".t3kbak")
            })
        };
        let find_lang_pack = || {
            paths.iter().find(|p| {
                let lower = p.to_string_lossy().to_ascii_lowercase();
                lower.ends_with(".t3klang.json")
            })
        };
        match self.active_page.as_str() {
            "dialog_enhancer" => {
                self.handle_dialog_enhancer_dropped_paths(paths, cx);
            }
            "file_locksmith" => {
                self.handle_file_locksmith_dropped_paths(paths, window, cx);
            }
            "backup" => {
                if let Some(pkg) = find_backup_pkg() {
                    self.handle_backup_dropped_package_path(pkg, window, cx);
                } else {
                    self.toast_text = Some((
                        i18n::tr_zh_str("请拖入 .t3kpack 或 .t3kbak 格式的 Tools3000 备份包"),
                        true,
                    ));
                    cx.notify();
                }
            }
            "general" => {
                if let Some(pkg) = find_backup_pkg() {
                    self.navigate("backup", None, cx);
                    self.handle_backup_dropped_package_path(pkg, window, cx);
                } else {
                    self.handle_general_langpack_dropped_paths(paths, cx);
                }
            }
            _ => {
                if let Some(pkg) = find_backup_pkg() {
                    self.navigate("backup", None, cx);
                    self.handle_backup_dropped_package_path(pkg, window, cx);
                } else if find_lang_pack().is_some() {
                    self.navigate("general", None, cx);
                    self.handle_general_langpack_dropped_paths(paths, cx);
                } else {
                    self.toast_text = Some((
                        i18n::tr_zh_str(
                            "当前页面暂不支持文件拖放（可前往「备份与同步」「对话框助手」「文件占用解锁」「常规设置」或「问题反馈」使用拖放）",
                        ),
                        false,
                    ));
                    cx.notify();
                }
            }
        }
    }
}
