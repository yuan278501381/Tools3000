// ─────────────────────────────────────────────────────────────────────────────
// ipc_errors.rs — 后端 IPC 错误码到自然中文指引的单一事实源翻译器
//
// 架构职责：独立于纯视觉原语层 (ui_primitives)，仅供上层业务视图（设置中心 /
// 全局搜索 / 待办清单）将 C++ 主引擎原始错误码转换为人类友好的自然中文提示。
// ─────────────────────────────────────────────────────────────────────────────

/// 全局统一后端错误码自然中文翻译（严禁裸露英文错误码给终端用户）
pub fn friendly_backend_error(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "操作未完成，请稍后重试".into();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("window kit is not running") || lower.contains("window_kit_control_not_ready")
    {
        return "窗口引擎正在按需唤醒，请稍候 1 秒后再试".into();
    }
    if lower.contains("window_kit_binary_missing")
        || lower.contains("tools3000_windowkit.exe not found")
    {
        return "未找到 Tools3000_WindowKit.exe，请重新安装或修复组件".into();
    }
    if lower.contains("window_kit_launch_failed") {
        return "窗口引擎启动失败，请检查安全软件拦截状态".into();
    }
    if lower.contains("tray_minimize_disabled") {
        return "请先在「窗口轻工具」中开启最小化到托盘功能".into();
    }
    if lower.contains("search service initializing") || lower.contains("search service starting") {
        return "全盘索引服务正在极速加载中，就绪后自动刷新结果".into();
    }
    if lower.contains("search window was not explicitly shown") {
        return "请通过搜索快捷键或界面入口显式打开搜索窗口".into();
    }
    if lower.contains("invalid_webdav_url") {
        return "请先填写有效的 WebDAV 服务器地址（以 https:// 开头）".into();
    }
    if lower.contains("invalid_s3") || lower.contains("missing_s3") {
        return "请先完整填写对象存储 Endpoint、Bucket 与访问凭据".into();
    }
    if lower.contains("invalid_folder") || lower.contains("missing_folder") {
        return "请先选择有效的本地同步盘备份目录".into();
    }
    if lower.contains("duplicate_trigger") {
        return "已存在相同的快捷短语触发词，请更换一个缩写".into();
    }
    if lower.contains("workflow_disabled") {
        return "该动作流已停用，请先开启右侧开关后再运行".into();
    }
    if lower.contains("workflow_not_found") {
        return "未找到该动作流配置，请刷新后重试".into();
    }
    if lower.contains("workflow_name_empty") {
        return "请先填写动作流名称".into();
    }
    if lower.contains("ocr_requires_image") {
        return "离线 OCR 识字需要框选截屏、图片文件或剪贴板图片作为输入".into();
    }
    if lower.contains("timeout") {
        return "操作响应超时，请稍后重试".into();
    }
    if lower.contains("unknown action") || lower.contains("method not found") {
        return "该功能需要最新主引擎支持，请检查主程序运行状态".into();
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendly_backend_error_translates_all_known_english_codes() {
        assert!(friendly_backend_error("window kit is not running").contains("窗口引擎"));
        assert!(
            friendly_backend_error("window_kit_binary_missing").contains("Tools3000_WindowKit.exe")
        );
        assert!(friendly_backend_error("search service initializing").contains("索引服务"));
        assert!(friendly_backend_error("invalid_webdav_url").contains("WebDAV"));
        assert!(friendly_backend_error("duplicate_trigger").contains("触发词"));
        assert!(friendly_backend_error("").contains("请稍后重试"));
    }
}
