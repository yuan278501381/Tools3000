// ─────────────────────────────────────────────────────────────────────────────
// ipc_errors.rs — 后端 IPC 错误码到多语言人类友好指引的单一事实源翻译器
//
// 架构职责：独立于纯视觉原语层 (ui_primitives)，仅供上层业务视图（设置中心 /
// 全局搜索 / 待办清单 / 翻译工作台）将标准化 `E_*` 结构化错误码与历史错误字串
// 转换为多语言自然提示（支持 16 语种 + RTL）。
// ─────────────────────────────────────────────────────────────────────────────

use crate::i18n;

struct ErrorCodeTranslation {
    code: &'static str,
    zh: &'static str,
    en: &'static str,
}

const STRUCTURED_ERROR_TABLE: &[ErrorCodeTranslation] = &[
    ErrorCodeTranslation {
        code: "E_CLI_METHOD_FORBIDDEN",
        zh: "该操作不允许通过外部命令行通道调用",
        en: "This operation is forbidden over the external CLI channel.",
    },
    ErrorCodeTranslation {
        code: "E_POLICY_LOCKED",
        zh: "该配置项已由企业策略锁定，当前账号不可修改",
        en: "This setting is locked by enterprise policy and cannot be modified.",
    },
    ErrorCodeTranslation {
        code: "E_GUI_ONLY_PROTECTED",
        zh: "该受保护操作仅允许通过桌面端安全界面确认触发",
        en: "This protected action can only be confirmed from the desktop GUI.",
    },
    ErrorCodeTranslation {
        code: "E_PATH_ACCESS_DENIED",
        zh: "无权访问目标路径或路径超出允许的安全范围",
        en: "Access to the target path was denied or is outside the allowed security boundary.",
    },
    ErrorCodeTranslation {
        code: "E_RATE_LIMITED",
        zh: "请求过于频繁，已触发保护限流，请稍后再试",
        en: "Too many requests triggered rate limiting. Please try again shortly.",
    },
    ErrorCodeTranslation {
        code: "E_INVALID_URL",
        zh: "目标地址格式无效或不符合安全访问策略",
        en: "The target URL is invalid or blocked by security policy.",
    },
    ErrorCodeTranslation {
        code: "E_L1_DISABLED",
        zh: "该敏感只读能力默认关闭，请先在桌面端设置中显式开启",
        en: "This sensitive read-only capability is disabled by default. Enable it in desktop Settings first.",
    },
    ErrorCodeTranslation {
        code: "E_SENSITIVE_REDACTED",
        zh: "内容触发敏感凭据安全保护，已自动脱敏拦截",
        en: "Content matched sensitive credential rules and was redacted for protection.",
    },
    ErrorCodeTranslation {
        code: "E_APPROVAL_REQUIRED",
        zh: "该高危动作需要先在桌面端审批确认后方可执行",
        en: "This high-risk action requires explicit desktop approval before execution.",
    },
    ErrorCodeTranslation {
        code: "E_APPROVAL_QUEUE_FULL",
        zh: "待审批高危动作草稿已达上限，请先处理当前审批卡片",
        en: "Pending high-risk approval queue is full. Please resolve an active approval first.",
    },
    ErrorCodeTranslation {
        code: "E_APPROVAL_CALMDOWN_ACTIVE",
        zh: "为防误触，请等待 500 毫秒冷静期结束后再确认执行",
        en: "To prevent accidental confirmation, please wait for the 500 ms cooldown.",
    },
    ErrorCodeTranslation {
        code: "E_APPROVAL_EXPIRED",
        zh: "该高危动作审批请求已过期或已失效，请重新发起",
        en: "This approval request has expired or is no longer valid. Please initiate it again.",
    },
    ErrorCodeTranslation {
        code: "E_AIRGAP_BLOCKED",
        zh: "当前处于离线断网安全模式，已拦截外部网络请求",
        en: "Airgap offline mode is active; outbound network requests are blocked.",
    },
    ErrorCodeTranslation {
        code: "E_EXTERNAL_API_DISABLED",
        zh: "外部控制接口当前已关闭，请在设置中启用后再试",
        en: "External control API is disabled. Enable it in Settings first.",
    },
    ErrorCodeTranslation {
        code: "E_FEATURE_DISABLED",
        zh: "对应功能模块当前未启用，请先在「功能模块」中开启",
        en: "This feature module is currently disabled. Enable it in Modules first.",
    },
    ErrorCodeTranslation {
        code: "E_FORBIDDEN_CUSTOM_OCR_URL",
        zh: "出于安全校验策略，仅允许从官方可信源下载 OCR 模型或脚本包",
        en: "Only official trusted sources are allowed for downloading OCR models or script packs.",
    },
    ErrorCodeTranslation {
        code: "E_ENDPOINT_OVERRIDE_FORBIDDEN",
        zh: "生产环境禁止通过外部参数覆盖服务端点地址",
        en: "Overriding the service endpoint via external parameters is forbidden in production.",
    },
    ErrorCodeTranslation {
        code: "E_HOST_OFFLINE",
        zh: "Tools3000 主程序当前未运行，请先启动主程序后再试",
        en: "Tools3000 host is offline. Please start the main application first.",
    },
    ErrorCodeTranslation {
        code: "E_INVALID_PARAMS",
        zh: "请求参数不完整或格式无效，请检查输入后重试",
        en: "Request parameters are incomplete or invalid. Please check and try again.",
    },
    ErrorCodeTranslation {
        code: "E_TRANSPORT_IO",
        zh: "与后台引擎通信失败，请检查主程序运行状态后重试",
        en: "Communication with the host engine failed. Please check the host status and try again.",
    },
    ErrorCodeTranslation {
        code: "E_UNKNOWN_TOOL",
        zh: "未识别的功能指令，请检查组件版本是否匹配",
        en: "Unknown command or tool. Please verify your component versions match.",
    },
    ErrorCodeTranslation {
        code: "E_DRY_RUN_UNSUPPORTED",
        zh: "当前操作不支持试运行预览模式",
        en: "Dry-run preview mode is not supported for this operation.",
    },
    ErrorCodeTranslation {
        code: "UPDATE_INTEGRITY_FAILED",
        zh: "更新安装包完整性或数字签名校验未通过，已自动中止并清理",
        en: "Update package integrity or signature verification failed and was aborted.",
    },
];

/// 从原始错误信息中提取标准化结构化错误码（如 `E_POLICY_LOCKED`、`[E_RATE_LIMITED]`、`E_INVALID_URL: ...`）
pub fn extract_structured_error_code(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    for entry in STRUCTURED_ERROR_TABLE {
        if let Some(pos) = upper.find(entry.code) {
            let before_ok = pos == 0
                || !upper.as_bytes()[pos - 1].is_ascii_alphanumeric()
                    && upper.as_bytes()[pos - 1] != b'_';
            let after_idx = pos + entry.code.len();
            let after_ok = after_idx == upper.len()
                || !upper.as_bytes()[after_idx].is_ascii_alphanumeric()
                    && upper.as_bytes()[after_idx] != b'_';
            if before_ok && after_ok {
                return Some(entry.code);
            }
        }
    }
    None
}

/// 按标准化结构化错误码查表翻译
pub fn translate_structured_error_code(code: &str) -> Option<String> {
    let norm = code.trim().to_ascii_uppercase();
    STRUCTURED_ERROR_TABLE
        .iter()
        .find(|entry| entry.code == norm)
        .map(|entry| i18n::t_or_str("", entry.zh, entry.en))
}

/// 全局统一后端错误码多语言自然翻译（优先结构化错误码映射表，保留历史小写子串兼容兜底）
pub fn friendly_backend_error(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return i18n::t_or_str(
            "",
            "操作未完成，请稍后重试",
            "The action did not complete. Please try again later.",
        );
    }

    if let Some(code) = extract_structured_error_code(trimmed)
        && let Some(msg) = translate_structured_error_code(code)
    {
        return msg;
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("window kit is not running") || lower.contains("window_kit_control_not_ready")
    {
        return i18n::t_or_str(
            "",
            "窗口引擎正在按需唤醒，请稍候 1 秒后再试",
            "The Window Manager engine is waking up on demand. Please try again in 1 second.",
        );
    }
    if lower.contains("window_kit_binary_missing")
        || lower.contains("tools3000_windowkit.exe not found")
        || lower.contains("tools3000_overlay.exe not found")
    {
        return i18n::t_or_str(
            "",
            "未找到 Tools3000_WindowKit.exe，请重新安装或修复组件",
            "Tools3000_WindowKit.exe was not found. Please reinstall or repair the component.",
        )
        .replace("Tools3000_WindowKit.exe", "Tools3000_Overlay.exe");
    }
    if lower.contains("window_kit_launch_failed") {
        return i18n::t_or_str(
            "",
            "窗口引擎启动失败，请检查安全软件拦截状态",
            "Failed to start the Window Manager engine. Please check if security software is blocking it.",
        );
    }
    if lower.contains("tray_minimize_disabled") {
        return i18n::t_or_str(
            "",
            "请先在「窗口轻工具」中开启最小化到托盘功能",
            "Please enable Minimize to Tray in Window Utilities first.",
        );
    }
    if lower.contains("search service initializing") || lower.contains("search service starting") {
        return i18n::t_or_str(
            "",
            "全盘索引服务正在极速加载中，就绪后自动刷新结果",
            "The full-disk search index service is loading. Results will refresh automatically when ready.",
        );
    }
    if lower.contains("search window was not explicitly shown") {
        return i18n::t_or_str(
            "",
            "请通过搜索快捷键或界面入口显式打开搜索窗口",
            "Please open the Search window explicitly via shortcut or UI entry.",
        );
    }
    if lower.contains("invalid_webdav_url") {
        return i18n::t_or_str(
            "",
            "请先填写有效的 WebDAV 服务器地址（以 https:// 开头）",
            "Please enter a valid WebDAV server URL starting with https://.",
        );
    }
    if lower.contains("invalid_s3") || lower.contains("missing_s3") {
        return i18n::t_or_str(
            "",
            "请先完整填写对象存储 Endpoint、Bucket 与访问凭据",
            "Please fill in the object storage Endpoint, Bucket, and access credentials.",
        );
    }
    if lower.contains("invalid_folder") || lower.contains("missing_folder") {
        return i18n::t_or_str(
            "",
            "请先选择有效的本地同步盘备份目录",
            "Please select a valid local sync folder for backup.",
        );
    }
    if lower.contains("backup_requires_newer_app") {
        return i18n::t_or_str(
            "",
            "该快照由更高版本的 Tools3000 创建，请先升级软件后再还原",
            "This backup snapshot was created by a newer version of Tools3000. Please update the app first.",
        );
    }
    if lower.contains("no_remote_snapshots") {
        return i18n::t_or_str(
            "",
            "云端尚无可用快照，请先推送本机配置至云端",
            "No remote snapshot is available yet. Push your local settings first.",
        );
    }
    if lower.contains("sync_conflict") {
        return i18n::t_or_str(
            "",
            "检测到本机与云端同时有新改动，请在同步栏手动选择覆盖方向",
            "Both local and cloud settings changed. Choose a sync direction in the sync panel.",
        );
    }
    if lower.contains("empty_passphrase") {
        return i18n::t_or_str(
            "",
            "已启用端到端加密，请先填写加密口令",
            "End-to-end encryption is enabled. Please enter an encryption passphrase first.",
        );
    }
    if lower.contains("system_registry_confirmation_required") {
        return i18n::tr_zh_str("修改 Windows 系统主题注册表前需要您的显式确认");
    }
    if lower.contains("autostart_elevation_cancelled") {
        return i18n::t_or_str(
            "",
            "已取消管理员权限确认，开机自启动状态保持不变",
            "Administrator confirmation was cancelled; Start with Windows remains unchanged.",
        );
    }
    if lower.contains("autostart_access_denied") {
        return i18n::t_or_str(
            "",
            "修改管理员开机自启动任务需要管理员权限，请批准权限提示或以管理员身份运行",
            "Administrator privileges are required to modify the elevated startup task.",
        );
    }
    if lower.contains("autostart_blocked_non_production") {
        return i18n::t_or_str(
            "",
            "当前运行于开发/测试目录，已保护系统开机自启动不被覆写",
            "Running from a development/test build directory; system startup registration was skipped.",
        );
    }
    if lower.contains("autostart_apply_failed") {
        return i18n::t_or_str(
            "",
            "更新 Windows 开机自启动失败，请检查系统任务计划服务或安全软件拦截",
            "Failed to update Windows startup registration. Please check Task Scheduler or security software.",
        );
    }
    if lower.contains("empty_scope_apps") {
        return i18n::tr_zh_str(
            "请至少添加一个目标应用进程（如 wechat.exe），或切回「全部应用」",
        );
    }
    if lower.contains("duplicate_trigger") {
        return i18n::tr_zh_str(
            "同一生效应用范围下已存在相同触发词；若需按应用区分不同展开内容，请切换为「仅指定应用」并选择不同软件",
        );
    }
    if lower.contains("workflow_disabled") {
        return i18n::t_or_str(
            "",
            "该动作流已停用，请先开启右侧开关后再运行",
            "This workflow is disabled. Please turn it on before running.",
        );
    }
    if lower.contains("workflow_not_found") {
        return i18n::t_or_str(
            "",
            "未找到该动作流配置，请刷新后重试",
            "Workflow configuration not found. Please refresh and try again.",
        );
    }
    if lower.contains("workflow_name_empty") {
        return i18n::t_or_str(
            "",
            "请先填写动作流名称",
            "Please enter a workflow name first.",
        );
    }
    if lower.contains("ocr_requires_image") {
        return i18n::t_or_str(
            "",
            "离线 OCR 识字需要框选截屏、图片文件或剪贴板图片作为输入",
            "Offline OCR requires a screen capture region, image file, or clipboard image.",
        );
    }
    if lower.contains("too_many_clips") {
        return i18n::t_or_str(
            "",
            "单次反馈最多附带 1 段短录屏，请先移除已有短片",
            "Only 1 short clip can be attached per feedback. Remove the existing clip first.",
        );
    }
    if lower.contains("screenshots_total_too_large") {
        return i18n::t_or_str(
            "",
            "多媒体附件总体积超过 8 MB 上限，请移除部分截图或压短录屏后再提交",
            "Total media attachments exceed the 8 MB limit. Remove a screenshot or shorten the clip.",
        );
    }
    if lower.contains("screenshot_too_large") {
        return i18n::t_or_str(
            "",
            "单个附件超过 5 MB 上限，短录屏建议压短至 10~15 秒或转为 GIF / WebP 后再粘贴",
            "Attachment exceeds the 5 MB limit; trim videos to 10-15s or convert to GIF/WebP first.",
        );
    }
    if lower.contains("policy_locked") {
        return i18n::t_or_str(
            "",
            "该配置项已由企业策略锁定，当前账号不可修改",
            "This setting is locked by enterprise policy and cannot be modified.",
        );
    }
    if lower.contains("gui_only_protected") {
        return i18n::t_or_str(
            "",
            "该受保护操作仅允许通过桌面端安全界面确认触发",
            "This protected action can only be confirmed from the desktop GUI.",
        );
    }
    if lower.contains("approval_queue_full") {
        return i18n::t_or_str(
            "",
            "待审批高危动作草稿已达上限，请先处理当前审批卡片",
            "Pending high-risk approval queue is full. Please resolve an active approval first.",
        );
    }
    if lower.contains("approval_calmdown_active") {
        return i18n::t_or_str(
            "",
            "为防误触，请等待 500 毫秒冷静期结束后再确认执行",
            "To prevent accidental confirmation, please wait for the 500 ms cooldown.",
        );
    }
    if lower.contains("approval_expired") {
        return i18n::t_or_str(
            "",
            "该高危动作审批请求已过期或已失效，请重新发起",
            "This approval request has expired or is no longer valid. Please initiate it again.",
        );
    }
    if lower.contains("timeout") {
        return i18n::t_or_str(
            "",
            "操作响应超时，请稍后重试",
            "The operation timed out. Please try again later.",
        );
    }
    if lower.contains("unknown action") || lower.contains("method not found") {
        return i18n::t_or_str(
            "",
            "该功能需要最新主引擎支持，请检查主程序运行状态",
            "This feature requires the latest host engine. Please check that the main app is running.",
        );
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendly_backend_error_translates_all_known_english_codes() {
        let _guard = crate::i18n::TEST_LOCALE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::i18n::set_locale_state("zh-CN", None, None, Some(""), Some(std::collections::HashMap::new()));
        assert!(friendly_backend_error("window kit is not running").contains("窗口引擎"));
        let missing_zh = friendly_backend_error("window_kit_binary_missing");
        assert!(missing_zh.contains("Tools3000_Overlay.exe"));
        assert!(!missing_zh.contains("Tools3000_WindowKit.exe"));
        assert!(
            friendly_backend_error("Tools3000_WindowKit.exe not found")
                .contains("Tools3000_Overlay.exe")
        );
        assert!(
            friendly_backend_error("Tools3000_Overlay.exe not found")
                .contains("Tools3000_Overlay.exe")
        );
        assert!(friendly_backend_error("search service initializing").contains("索引服务"));
        assert!(friendly_backend_error("invalid_webdav_url").contains("WebDAV"));
        assert!(friendly_backend_error("empty_scope_apps").contains("wechat.exe"));
        assert!(friendly_backend_error("duplicate_trigger").contains("触发词"));
        assert!(friendly_backend_error("E_POLICY_LOCKED").contains("企业策略"));
        assert!(friendly_backend_error("AUTOSTART_ELEVATION_CANCELLED").contains("管理员权限"));
        assert!(friendly_backend_error("AUTOSTART_BLOCKED_NON_PRODUCTION").contains("开发/测试"));
        assert!(friendly_backend_error("E_APPROVAL_CALMDOWN_ACTIVE").contains("500"));
        assert!(friendly_backend_error("").contains("请稍后重试"));

        // 切至英文时返回对应英文友好错误提示
        crate::i18n::set_locale_state("en", None, None, Some(""), Some(std::collections::HashMap::new()));
        assert!(friendly_backend_error("window kit is not running").contains("Window Manager engine"));
        assert!(
            friendly_backend_error("window_kit_binary_missing").contains("Tools3000_Overlay.exe")
        );
        assert!(friendly_backend_error("empty_scope_apps").contains("target app"));
        assert!(friendly_backend_error("duplicate_trigger").contains("same app scope"));
        assert!(friendly_backend_error("").contains("try again"));
        crate::i18n::set_locale_state("zh-CN", None, None, Some(""), Some(std::collections::HashMap::new()));
    }

    #[test]
    fn structured_error_code_table_matches_standardized_codes_in_zh_and_en() {
        let _guard = crate::i18n::TEST_LOCALE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let required_codes = [
            "E_CLI_METHOD_FORBIDDEN",
            "E_POLICY_LOCKED",
            "E_GUI_ONLY_PROTECTED",
            "E_PATH_ACCESS_DENIED",
            "E_RATE_LIMITED",
            "E_INVALID_URL",
            "E_L1_DISABLED",
            "E_SENSITIVE_REDACTED",
            "E_APPROVAL_REQUIRED",
            "E_AIRGAP_BLOCKED",
        ];

        crate::i18n::set_locale_state("zh-CN", None, None, Some(""), Some(std::collections::HashMap::new()));
        for code in required_codes {
            assert_eq!(extract_structured_error_code(code), Some(code));
            assert_eq!(
                extract_structured_error_code(&format!("[{code}] detail payload")),
                Some(code)
            );
            let translated = friendly_backend_error(code);
            assert_ne!(translated, code, "code {code} must translate to friendly Chinese");
        }

        crate::i18n::set_locale_state("en", None, None, Some(""), Some(std::collections::HashMap::new()));
        for code in required_codes {
            let translated = friendly_backend_error(&format!("{code}: extra context"));
            assert_ne!(translated, code, "code {code} must translate to friendly English");
            assert!(
                !translated.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)),
                "English translation for {code} leaked Chinese: {translated}"
            );
        }

        // 子串边界不得误匹配（如 MY_E_RATE_LIMITED_2）
        assert_eq!(extract_structured_error_code("MY_E_RATE_LIMITED_2"), None);
        // 小写历史兜底仍有效
        assert!(friendly_backend_error("gui_only_protected").contains("desktop GUI"));
        crate::i18n::set_locale_state("zh-CN", None, None, Some(""), Some(std::collections::HashMap::new()));
    }
}
