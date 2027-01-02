use super::choices::*;
use super::*;

// 辅助宏，大幅提升全量 24 页 Schema 可读性与零错位保障
macro_rules! def_toggle {
    ($id:expr, $page:expr, $tab:expr, $sec_zh:expr, $sec_en:expr, $lvl:expr, $dom:expr, $fp:expr, $rpc:expr, $dft:expr, $zh:expr, $en:expr, $dzh:expr, $den:expr, $kw:expr) => {
        SettingDef {
            id: $id, page_id: $page, tab_id: $tab, section_zh: $sec_zh, section_en: $sec_en,
            level: $lvl, kind: ControlKind::Toggle, domain: $dom, field_path: $fp, rpc_method: $rpc,
            default_json: $dft, label_key: "", desc_key: "", fallback_zh: $zh, fallback_en: $en,
            desc_fallback_zh: $dzh, desc_fallback_en: $den, keywords: $kw,
            min_val: 0, max_val: 0, step_val: 1, unit: "", choices: &[],
            hotkey_or_action: "", secondary_action: "", danger_action: false,
            depends_on: None, locked_by_flag: None,
        }
    };
}

macro_rules! def_choice {
    ($id:expr, $page:expr, $tab:expr, $sec_zh:expr, $sec_en:expr, $lvl:expr, $dom:expr, $fp:expr, $rpc:expr, $dft:expr, $choices:expr, $zh:expr, $en:expr, $dzh:expr, $den:expr, $kw:expr) => {
        SettingDef {
            id: $id, page_id: $page, tab_id: $tab, section_zh: $sec_zh, section_en: $sec_en,
            level: $lvl, kind: ControlKind::Choice, domain: $dom, field_path: $fp, rpc_method: $rpc,
            default_json: $dft, label_key: "", desc_key: "", fallback_zh: $zh, fallback_en: $en,
            desc_fallback_zh: $dzh, desc_fallback_en: $den, keywords: $kw,
            min_val: 0, max_val: 0, step_val: 1, unit: "", choices: $choices,
            hotkey_or_action: "", secondary_action: "", danger_action: false,
            depends_on: None, locked_by_flag: None,
        }
    };
}

macro_rules! def_int {
    ($id:expr, $page:expr, $tab:expr, $sec_zh:expr, $sec_en:expr, $lvl:expr, $dom:expr, $fp:expr, $rpc:expr, $dft:expr, $min:expr, $max:expr, $step:expr, $unit:expr, $zh:expr, $en:expr, $dzh:expr, $den:expr, $kw:expr) => {
        SettingDef {
            id: $id, page_id: $page, tab_id: $tab, section_zh: $sec_zh, section_en: $sec_en,
            level: $lvl, kind: ControlKind::IntStepper, domain: $dom, field_path: $fp, rpc_method: $rpc,
            default_json: $dft, label_key: "", desc_key: "", fallback_zh: $zh, fallback_en: $en,
            desc_fallback_zh: $dzh, desc_fallback_en: $den, keywords: $kw,
            min_val: $min, max_val: $max, step_val: $step, unit: $unit, choices: &[],
            hotkey_or_action: "", secondary_action: "", danger_action: false,
            depends_on: None, locked_by_flag: None,
        }
    };
}

/// 定点浮点步进器宏：`min` / `max` / `step` 传入百分位整数（×100），`dft` 为真实浮点 JSON 文本
macro_rules! def_float {
    ($id:expr, $page:expr, $tab:expr, $sec_zh:expr, $sec_en:expr, $lvl:expr, $dom:expr, $fp:expr, $rpc:expr, $dft:expr, $min_h:expr, $max_h:expr, $step_h:expr, $unit:expr, $zh:expr, $en:expr, $dzh:expr, $den:expr, $kw:expr) => {
        SettingDef {
            id: $id, page_id: $page, tab_id: $tab, section_zh: $sec_zh, section_en: $sec_en,
            level: $lvl, kind: ControlKind::FloatStepper, domain: $dom, field_path: $fp, rpc_method: $rpc,
            default_json: $dft, label_key: "", desc_key: "", fallback_zh: $zh, fallback_en: $en,
            desc_fallback_zh: $dzh, desc_fallback_en: $den, keywords: $kw,
            min_val: $min_h, max_val: $max_h, step_val: $step_h, unit: $unit, choices: &[],
            hotkey_or_action: "", secondary_action: "", danger_action: false,
            depends_on: None, locked_by_flag: None,
        }
    };
}

macro_rules! def_text {
    ($id:expr, $page:expr, $tab:expr, $sec_zh:expr, $sec_en:expr, $lvl:expr, $dom:expr, $fp:expr, $rpc:expr, $dft:expr, $zh:expr, $en:expr, $dzh:expr, $den:expr, $kw:expr) => {
        SettingDef {
            id: $id, page_id: $page, tab_id: $tab, section_zh: $sec_zh, section_en: $sec_en,
            level: $lvl, kind: ControlKind::TextInput, domain: $dom, field_path: $fp, rpc_method: $rpc,
            default_json: $dft, label_key: "", desc_key: "", fallback_zh: $zh, fallback_en: $en,
            desc_fallback_zh: $dzh, desc_fallback_en: $den, keywords: $kw,
            min_val: 0, max_val: 0, step_val: 1, unit: "", choices: &[],
            hotkey_or_action: "", secondary_action: "", danger_action: false,
            depends_on: None, locked_by_flag: None,
        }
    };
}

macro_rules! def_path {
    ($id:expr, $page:expr, $tab:expr, $sec_zh:expr, $sec_en:expr, $lvl:expr, $dom:expr, $fp:expr, $rpc:expr, $open_lbl:expr, $zh:expr, $en:expr, $dzh:expr, $den:expr, $kw:expr) => {
        SettingDef {
            id: $id, page_id: $page, tab_id: $tab, section_zh: $sec_zh, section_en: $sec_en,
            level: $lvl, kind: ControlKind::PathPicker, domain: $dom, field_path: $fp, rpc_method: $rpc,
            default_json: "\"\"", label_key: "", desc_key: "", fallback_zh: $zh, fallback_en: $en,
            desc_fallback_zh: $dzh, desc_fallback_en: $den, keywords: $kw,
            min_val: 0, max_val: 0, step_val: 1, unit: "", choices: &[],
            hotkey_or_action: "", secondary_action: $open_lbl, danger_action: false,
            depends_on: None, locked_by_flag: None,
        }
    };
}

macro_rules! def_color {
    ($id:expr, $page:expr, $tab:expr, $sec_zh:expr, $sec_en:expr, $lvl:expr, $dom:expr, $fp:expr, $rpc:expr, $dft:expr, $zh:expr, $en:expr, $dzh:expr, $den:expr, $kw:expr) => {
        SettingDef {
            id: $id, page_id: $page, tab_id: $tab, section_zh: $sec_zh, section_en: $sec_en,
            level: $lvl, kind: ControlKind::ColorPicker, domain: $dom, field_path: $fp, rpc_method: $rpc,
            default_json: $dft, label_key: "", desc_key: "", fallback_zh: $zh, fallback_en: $en,
            desc_fallback_zh: $dzh, desc_fallback_en: $den, keywords: $kw,
            min_val: 0, max_val: 0, step_val: 1, unit: "", choices: &[],
            hotkey_or_action: "", secondary_action: "", danger_action: false,
            depends_on: None, locked_by_flag: None,
        }
    };
}

macro_rules! def_hotkey {
    ($id:expr, $page:expr, $tab:expr, $sec_zh:expr, $sec_en:expr, $lvl:expr, $hk:expr, $zh:expr, $en:expr, $dzh:expr, $den:expr, $kw:expr) => {
        SettingDef {
            id: $id, page_id: $page, tab_id: $tab, section_zh: $sec_zh, section_en: $sec_en,
            level: $lvl, kind: ControlKind::HotkeyRow, domain: "hotkeys", field_path: $hk, rpc_method: "hotkey.rebind",
            default_json: "\"\"", label_key: "", desc_key: "", fallback_zh: $zh, fallback_en: $en,
            desc_fallback_zh: $dzh, desc_fallback_en: $den, keywords: $kw,
            min_val: 0, max_val: 0, step_val: 1, unit: "", choices: &[],
            hotkey_or_action: $hk, secondary_action: "", danger_action: false,
            depends_on: None, locked_by_flag: None,
        }
    };
}

macro_rules! def_action {
    ($id:expr, $page:expr, $tab:expr, $sec_zh:expr, $sec_en:expr, $lvl:expr, $btn:expr, $btn2:expr, $danger:expr, $zh:expr, $en:expr, $dzh:expr, $den:expr, $kw:expr) => {
        SettingDef {
            id: $id, page_id: $page, tab_id: $tab, section_zh: $sec_zh, section_en: $sec_en,
            level: $lvl, kind: ControlKind::ActionRow, domain: "action", field_path: "", rpc_method: "",
            default_json: "null", label_key: "", desc_key: "", fallback_zh: $zh, fallback_en: $en,
            desc_fallback_zh: $dzh, desc_fallback_en: $den, keywords: $kw,
            min_val: 0, max_val: 0, step_val: 1, unit: "", choices: &[],
            hotkey_or_action: $btn, secondary_action: $btn2, danger_action: $danger,
            depends_on: None, locked_by_flag: None,
        }
    };
}

/// 全量 24 页 100% 真后端 RPC 契约配置项矩阵（覆盖全部标量、下拉、数值、浮点、热键、路径、取色与操作）
pub const SETTINGS_SCHEMA: &[SettingDef] = &[
    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 常规设置 (general) — general.updateSettings / autoStart.set
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("gen-autostart", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Essential, "general", "autoStart", "autoStart.set", "false", "开机自动启动", "Start with Windows", "登录后 3 秒轻核静默入托盘，热键即刻可用，后台任务错峰加载（零抢占 I/O）", "Launch lightweight core into tray 3s after sign-in with staggered background tasks", "autostart boot startup kaiji ziqidong"),
    def_toggle!("gen-admin", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Standard, "general", "runAsAdmin", "general.updateSettings", "true", "以管理员权限运行", "Run as Administrator", "允许在提权窗口上响应热键与手势；若第三方输入法无法上屏可关闭并重启", "Keep shortcuts active over elevated windows; turn off if a third-party IME cannot commit text", "admin uac elevated guanliyuan ime shurufa 输入法 权限隔离"),
    def_choice!("gen-fullscreen", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Essential, "general", "fullscreenMode", "general.updateSettings", "\"smart\"", FULLSCREEN_CHOICES, "全屏游戏自动避让策略", "Fullscreen Game Auto-Yield", "全屏游戏时自动暂停手势或热键，可在单条热键中设例外", "Pause gestures or hotkeys in fullscreen games with per-shortcut exemptions", "fullscreen game dnd ppt quanping youxi birang"),

    def_choice!("gen-language", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Essential, "general", "language", "general.updateSettings", "\"auto\"", UI_LANGUAGE_CHOICES, "界面显示语言", "Interface Language", "默认跟随系统语言，支持 16 种语言即时切换", "Follow system display language or choose from 16 locales", "language locale i18n yuyan"),
    def_choice!("gen-region", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Essential, "general", "regionPreference", "general.updateSettings", "\"auto\"", REGION_CHOICES, "地区偏好", "Region preference", "调整翻译服务推荐顺序和搜索示例，保留已配置的服务", "Adjust translation suggestions and search examples while keeping configured services", "region country localization diqu"),
    def_choice!("gen-ui-scale", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Essential, "general", "uiScale", "general.updateSettings", "\"auto\"", UI_SCALE_CHOICES, "全局界面缩放比例", "Global Interface Scale", "统一调节各界面与工具栏显示比例，支持高分屏自适应", "Uniformly scale all windows and toolbars with HiDPI boost", "scale zoom dpi hidpi size suofang gaofenshu daxiao ziti"),
    def_choice!("gen-font", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Advanced, "general", "fontFamily", "general.updateSettings", "\"auto\"", FONT_CHOICES, "界面显示字体", "Interface Font", "默认使用内置单文件思源黑体 500，防系统残缺字体劫持", "Defaults to bundled Noto Sans SC 500", "font typography noto ziti"),
    def_choice!("gen-tray-theme", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Standard, "general", "trayIconTheme", "general.updateSettings", "\"system\"", TRAY_THEME_CHOICES, "托盘图标风格", "Tray Icon Style", "自定义系统托盘区图标的明暗与配色形态", "Customize tray icon appearance", "tray icon theme tuopan tubiao"),
    def_choice!("gen-tray-click", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Standard, "general", "trayLeftClickAction", "general.updateSettings", "\"double_click\"", TRAY_CLICK_CHOICES, "左键点击托盘图标行为", "Tray Left-Click Action", "单击或双击系统托盘图标时触发的动作", "Action performed when left-clicking tray icon", "tray left click zuojian"),
    def_choice!("gen-tray-feature", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Standard, "general", "trayLeftClickFeature", "general.updateSettings", "\"screenshot\"", TRAY_FEATURE_CHOICES, "左键直达快捷功能", "Tray Left-Click Feature", "当左键行为设为“直达快捷功能”时执行的具体工具", "Feature launched on left-click", "tray feature shortcut")
        .with_dep("gen-tray-click", DepCondition::Equals("trigger_feature"), DepUnmetBehavior::Hide, "仅当托盘左键行为设为「直达快捷功能」时生效", "Only active when tray left-click is set to 'Trigger Feature'"),

    def_toggle!("gen-check-updates", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Standard, "general", "checkUpdates", "general.updateSettings", "true", "自动检查新版本更新", "Check for Updates Automatically", "定期向官方通道查询新版本并温和提醒", "Check official release channel automatically", "update version check gengxin"),
    def_toggle!("gen-auto-dl", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Standard, "general", "autoDownloadUpdates", "general.updateSettings", "true", "检测到新版本后后台自动下载", "Auto-Download Updates", "闲时静默拉取签名安装包，就绪后一键安装", "Download signed installer in background", "auto download update")
        .with_dep("gen-check-updates", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先开启「自动检查新版本更新」", "Enable 'Auto Check for Updates' first"),
    def_toggle!("gen-update-mirror", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Standard, "general", "updateMirrorEnabled", "general.updateSettings", "true", "启用国内官方镜像加速更新下载", "Enable Official CDN Mirror for Updates", "自动在 CNB 中国大陆官方镜像、边缘加速源与 GitHub Releases 间智能竞速择优，下载后仍强制本地校验官方 Ed25519 与 SHA-256 签名", "Automatically select the fastest official regional mirror and GitHub Releases, always verified locally against official Ed25519 and SHA-256 signatures", "update mirror cdn cnb r2 cloudflare speed jiasu jingxiang gengxin"),
    def_toggle!("gen-changelog-upd", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Standard, "general", "showChangelogOnUpdate", "general.updateSettings", "true", "更新后弹出版本更新日志", "Show Release Notes After Update", "升级后首次启动展示本版新特性摘要", "Show What's New dialog after upgrade", "changelog whatsnew"),
    def_toggle!("gen-privacy-ping", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Standard, "general", "anonymousUpdatePing", "general.updateSettings", "true", "匿名版本统计心跳（零设备 ID）", "Anonymous Version Ping", "仅统计大版本号与架构，不含任何设备标识或个人隐私", "Aggregate version stats only with zero personal IDs", "privacy ping telemetry yinsi"),

    def_choice!("gen-log-level", "general", "", "诊断日志与维护", "Diagnostics & Maintenance", SettingLevel::Advanced, "general", "logLevel", "general.updateSettings", "\"trace\"", LOG_LEVEL_CHOICES, "日志记录级别", "Log Level", "排查疑难问题时可临时切换至 DEBUG 或 TRACE", "Adjust diagnostic log verbosity", "log level debug trace rizhi"),
    def_choice!("gen-log-days", "general", "", "诊断日志与维护", "Diagnostics & Maintenance", SettingLevel::Advanced, "general", "logRetentionDays", "general.updateSettings", "7", LOG_DAYS_CHOICES, "日志自动保留天数", "Log Retention Days", "过期历史日志将在启动时自动清理释放空间", "Automatically prune old diagnostic logs", "log retention days"),
    def_action!("gen-act-logs", "general", "", "诊断日志与维护", "Diagnostics & Maintenance", SettingLevel::Standard, "导出诊断日志", "打开日志目录", false, "诊断日志导出与目录定位", "Diagnostic Logs", "一键打包脱敏运行日志与环境信息用于排障反馈", "Export diagnostic logs or open log folder", "export logs folder zhenduan"),
    def_action!("gen-act-reset", "general", "", "重置与恢复", "Danger Zone", SettingLevel::Advanced, "重置所有设置", "", true, "恢复全部出厂默认设置", "Reset All Settings", "危险操作：将清空所有自定义配置并还原出厂默认值（需二次确认）", "Reset all settings back to factory defaults", "reset default danger chongzhi"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 1b. 备份与同步 (backup) — 进阶旧版纯 JSON 导入导出兼容入口
    // ═══════════════════════════════════════════════════════════════════════════
    def_action!("gen-act-config-io", "backup", "", "进阶与兼容迁移", "Advanced & Legacy Migration", SettingLevel::Advanced, "导出配置", "导入配置", false, "旧版纯 JSON 配置导出与导入", "Legacy Raw JSON Config Export / Import", "仅导出或导入单份设置文件，完整迁移请用上方备份包", "Export or import settings JSON only; use backup package above for full migration", "export import config backup sync webdav s3 r2 oss onedrive dropbox t3kpack t3kbak snapshot encrypt daochu daoru beifen tongbu qianyi"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 截图与录屏 (capture) — 4 页签全量真实 RPC (capture.* + recording.* + ocr.*)
    // ═══════════════════════════════════════════════════════════════════════════
    // Tab 1: screenshot
    def_hotkey!("cap-hk-shot", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Essential, "Screenshot", "区域截图快捷键", "Screenshot Shortcut", "按下立即冻结屏幕并进入智能窗口探测与标注模式", "Capture screen area with smart window detection", "screenshot hotkey f1 jietu"),
    def_hotkey!("cap-hk-repeat", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Repeat Last Capture", "重复上次选区截图", "Repeat Last Capture", "按上一次框选的精确像素区域瞬间复截", "Re-capture the exact last selection", "repeat capture region"),
    def_hotkey!("cap-hk-quick-fullscreen", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Quick Fullscreen Capture", "静默全屏截图", "Quick Fullscreen Capture", "跳过框选界面，直接将当前屏幕画面静默写入剪贴板或保存目录", "Silently capture the full screen directly without selection overlay", "quick fullscreen capture screenshot quanping jietu"),
    def_hotkey!("cap-hk-quick-window", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Quick Window Capture", "静默窗口截图", "Quick Window Capture", "跳过框选界面，直接静默截取当前活动窗口画面", "Silently capture the active window directly without selection overlay", "quick window capture screenshot chuangkou jietu"),
    def_hotkey!("cap-hk-quick-pin", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Quick Pin Capture", "快速框选并立即贴图", "Quick Region Pin Capture", "框选松手直接贴到屏幕置顶，按住 Alt 可停留工具栏", "Pin selection on release; hold Alt to keep toolbar", "quick pin capture screenshot tietu jietu 屏幕贴图 贴图到屏幕 贴到桌面"),
    def_hotkey!("cap-hk-quick-copy", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Quick Copy Capture", "快速框选并立即复制", "Quick Region Copy Capture", "框选松手直接复制并退出，按住 Alt 可停留工具栏", "Copy selection and exit on release; hold Alt for toolbar", "quick copy capture screenshot fuzhi jietu"),
    def_hotkey!("cap-hk-quick-ocr", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Quick OCR Capture", "快速框选并立即识字 (OCR)", "Quick Region OCR Capture", "框选松手直接提取文字，按住 Alt 可停留工具栏", "Run OCR immediately on release; hold Alt for toolbar", "quick ocr capture extract text shizi wenzi jietu f1"),
    def_hotkey!("cap-hk-quick-translate", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Quick Translate Capture", "快速框选并立即翻译", "Quick Region Translate Capture", "框选松手直接翻译选区，按住 Alt 可停留工具栏", "Translate selection on release; hold Alt for toolbar", "quick translate capture screenshot fanyi jietu f1"),
    def_hotkey!("cap-hk-delayed", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Delayed Capture", "延时截图（倒计时截右键菜单）", "Delayed Capture (Countdown)", "倒计时后冻结屏幕，便于截取右键菜单与悬停提示", "Countdown before freeze to capture menus and tooltips", "delayed capture countdown timer menu yanshi daojishi youjian caidan jietu"),
    def_int!("cap-delay-secs", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "capture", "captureDelaySeconds", "capture.updateSettings", "3", 1, 10, 1, "s", "默认延时截图时长", "Default Delayed Capture Countdown", "延时截图默认倒计时秒数（1~10 秒）", "Default countdown duration (1-10s)", "captureDelaySeconds delay countdown seconds timer yanshi daojishi miaoshu"),
    def_action!("cap-act-try", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Essential, "立即体验截图", "", false, "快速测试截图与标注", "Try Screenshot Now", "即刻拉起原生 Direct2D 截图选区与标注工具栏", "Launch native screenshot overlay immediately", "try screenshot"),
    def_toggle!("cap-bypass-fs", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "capture", "autoBypassFullscreen", "capture.updateSettings", "true", "全屏独占应用自动避让截图热键", "Bypass in Fullscreen Apps", "防止全屏游戏内误触截图热键", "Avoid triggering inside fullscreen games", "capture fullscreen bypass"),

    def_text!("cap-sc-pin", "capture", "screenshot", "截图界面内动作快捷键", "In-Capture Action Shortcuts", SettingLevel::Standard, "capture", "shortcutPin", "capture.updateSettings", "\"Ctrl+T\"", "截图内「屏幕贴图」快捷键", "In-Capture Pin to Screen Shortcut", "在选区或标注状态下将当前画面贴到屏幕置顶（默认 Ctrl+T）", "Shortcut to pin selection to screen during capture", "shortcutPin capture pin 屏幕贴图 贴图到屏幕 贴到桌面"),
    def_text!("cap-sc-ocr", "capture", "screenshot", "截图界面内动作快捷键", "In-Capture Action Shortcuts", SettingLevel::Standard, "capture", "shortcutOcr", "capture.updateSettings", "\"Ctrl+O\"", "截图内「提取文字 (OCR)」快捷键", "In-Capture OCR Shortcut", "在选区状态下直接识别区域内文字（默认 Ctrl+O）", "Shortcut to run OCR during capture", "shortcutOcr capture ocr"),
    def_text!("cap-sc-translate", "capture", "screenshot", "截图界面内动作快捷键", "In-Capture Action Shortcuts", SettingLevel::Standard, "capture", "shortcutTranslate", "capture.updateSettings", "\"Ctrl+Shift+T\"", "截图内「原位翻译」快捷键", "In-Capture Translate Shortcut", "在选区状态下触发截图原位翻译（默认 Ctrl+Shift+T）", "Shortcut to translate selection during capture", "shortcutTranslate capture translate"),
    def_text!("cap-sc-qrcode", "capture", "screenshot", "截图界面内动作快捷键", "In-Capture Action Shortcuts", SettingLevel::Standard, "capture", "shortcutQrCode", "capture.updateSettings", "\"Ctrl+Q\"", "截图内「识别二维码」快捷键", "In-Capture QR Code Shortcut", "识别选区内二维码与条形码（默认 Ctrl+Q）", "Shortcut to scan QR codes during capture", "shortcutQrCode capture qr"),
    def_text!("cap-sc-scroll", "capture", "screenshot", "截图界面内动作快捷键", "In-Capture Action Shortcuts", SettingLevel::Standard, "capture", "shortcutScrollCapture", "capture.updateSettings", "\"Ctrl+L\"", "截图内「滚动长截图」快捷键", "In-Capture Scrolling Capture Shortcut", "进入长网页或长聊天记录自动拼接长截图（默认 Ctrl+L）", "Shortcut to start scrolling capture", "shortcutScrollCapture long screenshot"),

    def_toggle!("cap-copy-clip", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Essential, "capture", "copyToClipboard", "capture.updateSettings", "true", "截图完成自动复制到剪贴板", "Auto-Copy to Clipboard", "确认或双击选区后立即写入系统剪贴板", "Copy captured image to clipboard on confirm", "copyToClipboard copy clipboard fuzhi"),
    def_toggle!("cap-copy-drop-file", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Advanced, "capture", "copyAsDropFile", "capture.updateSettings", "false", "复制截图为图片文件", "Also Copy as Image File", "开启后可直接粘贴到文件夹，关闭兼容性更好", "Allow pasting screenshots into folders; off for broader app compatibility", "copyAsDropFile hdrop cf_hdrop file paste jianqieban zhantie"),
    def_toggle!("cap-save-file", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Essential, "capture", "saveToFile", "capture.updateSettings", "true", "同时自动保存到本地文件夹", "Auto-Save to Disk", "每次确认截图时自动按时间戳落盘一份图片", "Automatically save every capture to folder", "saveToFile auto save baocun"),
    def_path!("cap-save-dir", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Essential, "capture", "saveDirectory", "capture.updateSettings", "打开目录", "截图默认保存目录", "Screenshot Save Directory", "自动保存与快捷保存图片的默认目标文件夹", "Target folder for saved screenshots", "saveDirectory folder path mulu"),
    def_text!("cap-filename-tmpl", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Standard, "capture", "filenameTemplate", "capture.updateSettings", "\"Tools3000_{datetime}\"", "自动保存文件名模板", "Auto-Save Filename Template", "自定义自动保存命名规则，支持下方点击插入变量", "Customize auto-save filename pattern with variable tokens below", "filenameTemplate filename template naming pattern wenjianming moban zidongbaocun"),
    def_text!("cap-saveas-tmpl", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Standard, "capture", "saveAsFilenameTemplate", "capture.updateSettings", "\"\"", "另存为默认文件名模板", "Save-As Default Filename Template", "另存为默认命名规则，留空则沿用自动保存模板", "Default Save As filename template; leave blank to inherit auto-save template", "saveAsFilenameTemplate save as filename template timestamp lingcunwei wenjianming"),
    def_choice!("cap-after-select", "capture", "screenshot", "选区与交互行为", "Selection & Behavior", SettingLevel::Essential, "capture", "afterSelectionAction", "capture.updateSettings", "\"toolbar\"", CAP_AFTER_SELECT_CHOICES, "选区完成后动作", "Action on Selection Release", "选区松手后停留工具栏或直接复制/贴图，按住 Alt 可暂留", "Stay on toolbar or act immediately on release; hold Alt to keep toolbar", "afterSelectionAction release pin copy toolbar songshou tietu fuzhi"),
    def_toggle!("cap-dblclick-copy-marking", "capture", "screenshot", "选区与交互行为", "Selection & Behavior", SettingLevel::Standard, "capture", "doubleClickCopyWhileMarking", "capture.updateSettings", "true", "标注时双击空白区直接复制截图", "Double-Click Blank Area to Copy While Annotating", "拖拽标注后双击选区空白处即可直接复制并完成截图", "Double-click blank area after drag annotation to copy and finish", "doubleClickCopyWhileMarking double click copy annotate marking shuangji fuzhi biaozhu"),
    def_toggle!("cap-copy-color-exit", "capture", "screenshot", "选区与交互行为", "Selection & Behavior", SettingLevel::Standard, "capture", "copyColorAutoExit", "capture.updateSettings", "true", "取色复制后自动退出截图", "Auto-Exit After Copying Color", "未框选时按 C 复制色值后自动退出截图界面", "Exit capture overlay after pressing C to copy color before selection", "copyColorAutoExit color picker c copy exit quse se zhi tuichu"),
    def_toggle!("cap-scroll-auto", "capture", "screenshot", "选区与交互行为", "Selection & Behavior", SettingLevel::Standard, "capture", "scrollAutoStart", "capture.updateSettings", "false", "长截图进入后自动向下滚动", "Auto-Scroll on Scrolling Capture Start", "开启后进入长截图立即自动滚动，关闭则先手动就绪", "Start scrolling automatically on entry; off waits in manual mode", "scrollAutoStart long capture manual arrow key changjietu"),
    def_toggle!("cap-persist-history", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Standard, "capture", "persistHistory", "capture.updateSettings", "true", "重启后保留截图历史", "Persist Capture History Across Restarts", "本地缓存近期截图（上限 120MB），关闭则退出不留痕", "Cache recent screenshots locally (up to 120 MB); turn off for zero trace", "persistHistory history capture restart chongqi jietulishi"),
    SettingDef {
        id: "cap-keep-editable-layers",
        page_id: "capture",
        tab_id: "screenshot",
        section_zh: "标注与二次编辑",
        section_en: "Annotation & Re-Editing",
        level: SettingLevel::Standard,
        kind: ControlKind::Toggle,
        domain: "capture",
        field_path: "keepEditableLayers",
        rpc_method: "capture.updateSettings",
        default_json: "true",
        label_key: "capture.keepEditableLayersTitle",
        desc_key: "capture.keepEditableLayersDesc",
        fallback_zh: "保留已标注截图的可编辑图层",
        fallback_en: "Keep Editable Annotation Layers",
        desc_fallback_zh: "关闭后不再本地留存未打码原图，隐私更稳妥（开启时最多保留 100 份 / 120 MB，剪贴板删除时自动联动清理）",
        desc_fallback_en: "Turn off to stop keeping unredacted originals locally (when on, caches up to 100 items / 120 MB and auto-clears on clipboard delete)",
        keywords: "keepEditableLayers editable layer sidecar reannotate privacy mosaic redact 标注 图层 二次编辑 隐私 打码 原图 缓存",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: &[],
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },
    SettingDef {
        id: "cap-reannotate-clipboard-policy",
        page_id: "capture",
        tab_id: "screenshot",
        section_zh: "标注与二次编辑",
        section_en: "Annotation & Re-Editing",
        level: SettingLevel::Standard,
        kind: ControlKind::Choice,
        domain: "capture",
        field_path: "reannotateClipboardPolicy",
        rpc_method: "capture.updateSettings",
        default_json: "\"append\"",
        label_key: "capture.reannotateClipboardPolicyTitle",
        desc_key: "capture.reannotateClipboardPolicyDesc",
        fallback_zh: "重复编辑同一底图时的剪贴板记录",
        fallback_en: "Clipboard Entry on Re-Annotating Same Image",
        desc_fallback_zh: "二次编辑同一张截图并写入剪贴板时，选择追加为新历史版本或原位覆盖同底图旧记录",
        desc_fallback_en: "Choose whether re-annotating the same screenshot appends a new clipboard entry or updates the existing one in place",
        keywords: "reannotateClipboardPolicy append replace_base clipboard reannotate version history 重复编辑 同一底图 剪贴板 追加 覆盖",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: CAP_REANNOTATE_CLIPBOARD_POLICY_CHOICES,
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },
    def_choice!("cap-format", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Essential, "capture", "format", "capture.updateSettings", "\"png\"", CAP_FORMAT_CHOICES, "默认图片格式", "Image Format", "无损 PNG 或高压缩 JPG / WebP", "Image encoding format", "format png jpg webp bmp"),
    def_int!("cap-quality", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Standard, "capture", "quality", "capture.updateSettings", "90", 70, 100, 5, "%", "JPG / WebP 压缩质量", "Compression Quality", "数值越高画质越清晰，体积略增（仅 JPG / WebP 生效）", "Lossy compression quality", "quality jpg webp")
        .with_dep("cap-format", DepCondition::OneOf(&["jpg", "webp"]), DepUnmetBehavior::Hide, "仅在默认格式为 JPG / WebP 时生效", "Only active when default format is JPG / WebP"),
    def_toggle!("cap-sound", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Standard, "capture", "feedbackSoundEnabled", "capture.updateSettings", "false", "截图快门与操作音效总开关", "Capture Shutter Sound", "复制、保存或贴图完成时播放轻柔机械提示音", "Play subtle shutter feedback sound", "sound shutter feedback yinxiao"),
    def_toggle!("cap-sound-copy", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Advanced, "capture", "feedbackSoundCopy", "capture.updateSettings", "true", "复制成功提示音", "Sound on Copy", "复制到剪贴板时播放提示音", "Play sound when copying", "sound copy")
        .with_dep("cap-sound", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启快门音效总开关", "Enable shutter sound first"),
    def_toggle!("cap-sound-save", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Advanced, "capture", "feedbackSoundSave", "capture.updateSettings", "true", "保存文件提示音", "Sound on Save", "保存文件到本地时播放提示音", "Play sound when saving", "sound save")
        .with_dep("cap-sound", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启快门音效总开关", "Enable shutter sound first"),
    def_toggle!("cap-sound-qsave", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Advanced, "capture", "feedbackSoundQuickSave", "capture.updateSettings", "true", "快捷静默保存提示音", "Sound on Quick Save", "按 Ctrl+Shift+S 一键静默落盘时播放轻快提示音", "Play sound when quick-saving screenshot", "sound quick save")
        .with_dep("cap-sound", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启快门音效总开关", "Enable shutter sound first"),
    def_toggle!("cap-sound-paste", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Advanced, "capture", "feedbackSoundPaste", "capture.updateSettings", "true", "贴图生成提示音", "Sound on Pin", "生成桌面贴图时播放提示音", "Play sound when pinning", "sound pin")
        .with_dep("cap-sound", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启快门音效总开关", "Enable shutter sound first"),

    def_toggle!("cap-detect-win", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "autoDetectWindow", "capture.updateSettings", "true", "智能窗口与 UI 控件自动吸附", "Auto-Detect Windows & Controls", "鼠标滑过自动高精度识别窗口边框与子元素", "Highlight windows and UI elements on hover", "autoDetectWindow window snap"),
    def_choice!("cap-detect-granularity", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "elementDetectGranularity", "capture.updateSettings", "\"standard\"", CAP_ELEMENT_DETECT_GRANULARITY_CHOICES, "元素探测粒度", "Element Detection Granularity", "标准区块过滤零碎小按钮，精细控件适合逐元素选框", "Standard filters tiny controls; Fine targets individual elements", "elementDetectGranularity detect granularity block control fine standard 探测粒度 区块 精细")
        .with_dep("cap-detect-win", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启智能窗口与 UI 控件自动吸附", "Enable Auto-Detect Windows & Controls first"),
    def_toggle!("cap-crosshair", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "showCrosshair", "capture.updateSettings", "false", "显示像素放大镜与十字准星", "Show Magnifier & Crosshair", "辅助逐像素对齐与 HEX/RGB 取色", "Show pixel loupe and crosshair", "crosshair magnifier color picker"),
    def_toggle!("cap-cursor", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "includeCursor", "capture.updateSettings", "false", "截图中包含鼠标指针", "Include Mouse Cursor", "在最终截图画面中保留当前鼠标光标", "Include cursor in captured image", "cursor pointer"),
    def_toggle!("cap-hints", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "showShortcutHints", "capture.updateSettings", "true", "截图界面底部快捷键提示条", "Show Shortcut Hints", "在选区界面温和展示常用快捷键提示", "Display inline shortcut hints", "shortcut hints"),
    def_choice!("cap-floating-overlay-style", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "floatingOverlayStyle", "capture.updateSettings", "\"solid\"", CAP_FLOATING_OVERLAY_STYLE_CHOICES, "工具栏与贴图菜单质感", "Toolbar & Pin Menu Surface", "应用于截图、录屏、长截图工具栏与贴图右键菜单；纯净实底在深色窗口上对比度最高，光学毛玻璃采用高明度柔焦折射（不影响设置主窗口外观）", "Applies to capture, recording, scroll-capture toolbars and pin context menus; Solid gives maximum contrast on dark windows while Frosted adds high-luminance diffused glass (does not change main settings window)", "floatingOverlayStyle solid frosted glass toolbar menu 工具栏 贴图菜单 纯白 实底 毛玻璃 质感 清晰 对比度")
        .with_i18n_keys("capture.floatingOverlayStyle", "capture.floatingOverlayStyleDesc"),

    def_toggle!("cap-beauty-en", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellEnabled", "capture.updateSettings", "false", "启用截图美化分享外壳", "Enable Beauty Shell", "为分享截图自动套用画布衬底、macOS 窗口、极简边影或撕裂边缘", "Wrap screenshots with Canvas, macOS Window, Minimal Frame, or Torn Edge", "beauty shell macos minimal torn edge share meihua"),
    def_choice!("cap-beauty-style", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellStyle", "capture.updateSettings", "\"canvas\"", BEAUTY_STYLE_CHOICES, "美化外壳形态", "Shell Style", "在画布衬底、macOS 窗口、极简边影与撕裂边缘 4 种形态间切换", "Choose from Canvas, macOS Window, Minimal Frame, or Torn Edge", "beauty style canvas macos_window minimal_frame torn_edge 画布衬底 极简边影 撕裂边缘")
        .with_dep("cap-beauty-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图美化分享外壳", "Enable Screenshot Beauty Shell first"),
    def_choice!("cap-beauty-mactheme", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellMacTheme", "capture.updateSettings", "\"auto\"", BEAUTY_MAC_THEME_CHOICES, "macOS 标题栏明暗主题", "macOS Titlebar Theme", "自动适配截图亮度或固定浅色/深色红绿灯标题栏", "Auto, light, or dark macOS window chrome", "beauty macos theme")
        .with_dep("cap-beauty-style", DepCondition::Equals("macos_window"), DepUnmetBehavior::Hide, "仅在 macOS 窗口形态下生效", "Only active with macOS Window style"),
    def_choice!("cap-beauty-theme", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellTheme", "capture.updateSettings", "\"sunrise_coral\"", BEAUTY_THEME_CHOICES, "默认渐变背景预设", "Default Backdrop Preset", "8 套精调渐变画布背景质感", "Choose from 8 curated gradient backdrops", "beauty theme backdrop gradient")
        .with_dep("cap-beauty-style", DepCondition::Equals("canvas"), DepUnmetBehavior::Hide, "仅在画布衬底形态下生效", "Only active with Canvas style"),
    def_choice!("cap-beauty-pad", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellPadding", "capture.updateSettings", "-1", BEAUTY_PAD_CHOICES, "外边距留白", "Outer Padding", "智能自动按截图尺寸留白，或固定 4~64 px 画布外边距", "Auto or fixed canvas outer padding (4-64 px)", "beauty padding")
        .with_dep("cap-beauty-style", DepCondition::Equals("canvas"), DepUnmetBehavior::Hide, "仅在画布衬底形态下生效", "Only active with Canvas style"),
    def_toggle!("cap-beauty-min-border", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellMinimalBorder", "capture.updateSettings", "true", "显示 1px 发丝边框", "Show 1px Hairline Border", "在白底文档中自动描绘细腻发丝边防止粘连（与柔和阴影至少保留一项）", "Add a subtle 1px hairline border to prevent blending on light backgrounds", "beauty minimal frame border hairline 极简边影 边框")
        .with_i18n_keys("capture.beautyMinimalBorderTitle", "capture.beautyMinimalBorderDesc")
        .with_dep("cap-beauty-style", DepCondition::Equals("minimal_frame"), DepUnmetBehavior::Hide, "仅在极简边影形态下生效", "Only active with Minimal Frame style"),
    def_toggle!("cap-beauty-min-shadow", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellMinimalShadow", "capture.updateSettings", "true", "显示柔和悬浮阴影", "Show Soft Drop Shadow", "在透明画布外延叠加克制双层柔影增强立体层次（与边框至少保留一项）", "Add subtle layered drop shadow on transparent PNG output", "beauty minimal frame shadow 极简边影 柔影 阴影")
        .with_i18n_keys("capture.beautyMinimalShadowTitle", "capture.beautyMinimalShadowDesc")
        .with_dep("cap-beauty-style", DepCondition::Equals("minimal_frame"), DepUnmetBehavior::Hide, "仅在极简边影形态下生效", "Only active with Minimal Frame style"),
    def_choice!("cap-beauty-torn-edges", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellTornEdges", "capture.updateSettings", "2", BEAUTY_TORN_EDGES_CHOICES, "撕裂边缘方向", "Torn Edge Sides", "选择底边、顶边、左右、上下或四边纸张撕裂锯齿轮廓", "Choose which sides receive the organic torn-paper edge", "beauty torn edge mask sides 撕裂边缘 方向 底边 上下 左右 四边")
        .with_i18n_keys("capture.beautyTornEdgesTitle", "capture.beautyTornEdgesDesc")
        .with_dep("cap-beauty-style", DepCondition::Equals("torn_edge"), DepUnmetBehavior::Hide, "仅在撕裂边缘形态下生效", "Only active with Torn Edge style"),
    def_int!("cap-beauty-rad", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellRadius", "capture.updateSettings", "12", 0, 64, 4, "px", "内容圆角半径", "Corner Radius", "内嵌截图内容或未撕裂角的圆角弧度", "Screenshot or window corner radius", "beauty radius")
        .with_dep("cap-beauty-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图美化分享外壳", "Enable Screenshot Beauty Shell first"),
    SettingDef {
        id: "cap-overlay-renderer",
        page_id: "capture",
        tab_id: "screenshot",
        section_zh: "底层渲染与兼容性",
        section_en: "Rendering & Compatibility",
        level: SettingLevel::Advanced,
        kind: ControlKind::Choice,
        domain: "capture",
        field_path: "overlayRenderer",
        rpc_method: "capture.updateSettings",
        default_json: "\"auto\"",
        label_key: "capture.overlayRendererTitle",
        desc_key: "capture.overlayRendererDesc",
        fallback_zh: "截图画布渲染引擎",
        fallback_en: "Screenshot Overlay Renderer",
        desc_fallback_zh: "默认自动采用 DirectComposition 硬件合成并在异常时回退软件模式；若遇到特定显卡驱动截图黑屏，可切换为软件兼容模式",
        desc_fallback_en: "Uses DirectComposition hardware composition by default with automatic Software D2D fallback; switch to Software mode if a GPU driver causes a black overlay",
        keywords: "overlayRenderer renderer directcomposition dcomp software d2d black screen nvidia mpo directflip xuanran heiping 渲染 引擎 黑屏 兼容 软件 显卡",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: CAP_OVERLAY_RENDERER_CHOICES,
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },

    // Tab 2: pin_region
    def_hotkey!("cap-hk-pin-paste", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Essential, "Pin Paste", "剪贴板直接贴图", "Pin Clipboard", "将剪贴板中的图片或文字直接贴在屏幕最前方", "Pin clipboard image or text onto screen", "pin paste f3 tietu"),
    def_hotkey!("cap-hk-pin-toggle", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Standard, "Pin Toggle", "切换贴图鼠标穿透 / 冻结", "Toggle Pin Click-Through", "一键让贴图开启或取消鼠标点击穿透，边照抄边操作下层窗口", "Toggle click-through mode on active pins", "pin toggle passthrough"),
    def_hotkey!("cap-hk-pin-hide", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Standard, "Pin Hide All", "一键隐藏/恢复全部贴图", "Hide / Show All Pins", "临时隐藏屏幕全部贴图，再次按下原位恢复", "Toggle visibility of all pinned windows", "pin hide all"),
    def_hotkey!("cap-hk-pin-arrange", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Advanced, "Pin Arrange", "智能整齐排列贴图", "Arrange Pins", "按网格自动整理散落的多张贴图", "Auto-arrange all pinned images", "pin arrange"),
    def_hotkey!("cap-hk-pin-undo", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Standard, "Pin Undo Close", "恢复最近关闭的贴图", "Restore Last Closed Pin", "误关桌面贴图后一键按原坐标找回（默认 Shift+F3）", "Restore the most recently closed pin back to its original position (default Shift+F3)", "pin undo close restore huifu wuguan tietu shift f3"),
    def_toggle!("cap-pin-livetext", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Essential, "ocr", "liveTextOnPin", "ocr.updateSettings", "true", "贴图原位实况文本选字 (Live Text)", "Live Text Selection on Pins", "开启后贴图可直接划选文字，关闭则仅手动识字时启动", "Select text directly on pins; off runs OCR only on demand", "liveText pin ocr xuanzi"),
    def_choice!("cap-pin-mode", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinInteractionMode", "capture.updateSettings", "\"text_first\"", PIN_INTERACT_CHOICES, "贴图左键交互优先模式", "Pin Interaction Mode", "选字优先（边缘拖拽移动）或整图拖动优先", "Choose text selection first or window drag first", "pin interaction mode"),
    def_toggle!("cap-pin-border", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinShowBorder", "capture.updateSettings", "true", "显示贴图分组流光边框", "Show Pin Group Border", "按分组配色显示边框，单张贴图可按 B 键切换无边框", "Show group-colored pin border; press B on a pin for borderless", "pin border none borderless wubiankuang chuntu 无边框 纯图"),
    def_choice!("cap-pin-bstyle", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinBorderStyle", "capture.updateSettings", "\"soft_glow\"", PIN_BORDER_CHOICES, "贴图边框视觉风格", "Pin Border Style", "选择流光、阴影或无边框，单张贴图按 B 键可切无边框", "Soft glow, shadow, or borderless; press B on a pin to toggle", "pin border style none borderless wubiankuang chuntu ps 无边框 纯图")
        .with_dep("cap-pin-border", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启贴图分组流光边框", "Enable Pin Group Glow Border first"),
    def_toggle!("cap-pin-shadow", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinShowShadow", "capture.updateSettings", "true", "贴图显示悬浮阴影", "Show Pin Drop Shadow", "为贴图绘制柔和阴影，关闭后适合纯平面并排对比", "Draw soft drop shadow; turn off for flat comparison", "pinShowShadow shadow pin tietu yinying"),
    def_choice!("cap-pin-group-bar-mode", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinGroupBarMode", "capture.updateSettings", "\"off\"", PIN_GROUP_BAR_MODE_CHOICES, "顶部贴图分组导览栏", "Top Pin Group Bar", "默认隐藏免遮标签页，可设为按需浮现或始终置顶", "Hidden by default; set to Auto-Peek or Always Visible", "pinGroupBarMode group bar overlay fenzu daolanlan dingbu xuanfuchuang"),
    def_toggle!("cap-restore-pins", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "restorePinsOnStartup", "capture.updateSettings", "true", "重启后自动恢复桌面贴图", "Restore Desktop Pins on Startup", "自动本地保存桌面上的所有贴图（含图像、透明图、文本与动图及分组状态），重启应用后原位无感恢复", "Automatically save desktop pins (images, transparent PNGs, text, GIFs, and groups) locally and restore them seamlessly on restart", "restorePinsOnStartup restore pin persist session restart chongqi huifu tietu"),
    def_choice!("cap-pin-dbl", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinDoubleClickAction", "capture.updateSettings", "\"edit\"", PIN_DBLCLICK_CHOICES, "双击贴图动作", "Double-Click Pin Action", "双击贴图时进入标注编辑、折叠缩略或直接关闭", "Action on double-clicking a pin", "pin double click close screenshot shuangji guanbi jietu tietu close-pin 双击关闭 双击截图 关闭截图"),
    def_choice!("cap-pin-toolbar-trigger", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinToolbarTriggerMode", "capture.updateSettings", "\"hover\"", PIN_TOOLBAR_TRIGGER_CHOICES, "贴图工具栏显示时机", "Pin Toolbar Trigger", "控制贴图工具栏悬停浮现、单击显隐或始终隐藏", "Show pin toolbar on hover, click to toggle, or keep hidden", "pin toolbar trigger hover click never gongjulan xuanting danji yincang 贴图工具栏 悬停 单击 隐藏"),
    SettingDef {
        id: "cap-pin-fold-mode",
        page_id: "capture",
        tab_id: "pin_region",
        section_zh: "贴图选字与交互",
        section_en: "Pin Live Text & Behavior",
        level: SettingLevel::Standard,
        kind: ControlKind::Choice,
        domain: "capture",
        field_path: "pinFoldThumbnailMode",
        rpc_method: "capture.updateSettings",
        default_json: "\"smart\"",
        label_key: "capture.pinFoldThumbnailModeTitle",
        desc_key: "capture.pinFoldThumbnailModeDesc",
        fallback_zh: "折叠贴图缩略方式",
        fallback_en: "Folded Pin Thumbnail Style",
        desc_fallback_zh: "控制贴图折叠缩略时的取景与卡片比例：智能模式优先展示完整原图并自动裁去大面积纯色/透明留白或定位长图主体，也支持始终完整原图或局部一角裁剪",
        desc_fallback_en: "Choose how folded pins frame their thumbnail: Smart keeps normal images uncropped while trimming excessive uniform margins or framing salient bands in extreme tall/wide captures; also supports Full Image or top-left corner crop",
        keywords: "pinFoldThumbnailMode fold thumbnail smart full corner zhedie suolvetu tietu 折叠 缩略图 智能 完整 局部一角 裁剪",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: PIN_FOLD_THUMBNAIL_MODE_CHOICES,
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },
    SettingDef {
        id: "cap-pin-fold-hover-peek",
        page_id: "capture",
        tab_id: "pin_region",
        section_zh: "贴图选字与交互",
        section_en: "Pin Live Text & Behavior",
        level: SettingLevel::Standard,
        kind: ControlKind::Toggle,
        domain: "capture",
        field_path: "pinFoldHoverPeek",
        rpc_method: "capture.updateSettings",
        default_json: "true",
        label_key: "capture.pinFoldHoverPeekTitle",
        desc_key: "capture.pinFoldHoverPeekDesc",
        fallback_zh: "悬停缩略图轻预览",
        fallback_en: "Hover Quick-Peek on Folded Pins",
        desc_fallback_zh: "鼠标停留在已折叠的贴图缩略图上片刻（约 0.35 秒），在旁侧浮出完整原图轻预览（不抢焦点、点透、移开即隐）",
        desc_fallback_en: "Hover briefly (~0.35s) over a folded pin thumbnail to show a click-through full-image quick-peek card beside it without stealing focus",
        keywords: "pinFoldHoverPeek hover peek preview fold thumbnail xuanting yulan zhedie suolvetu 悬停 预览 折叠 缩略图 轻预览",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: &[],
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },
    SettingDef {
        id: "cap-pin-autofit",
        page_id: "capture",
        tab_id: "pin_region",
        section_zh: "贴图选字与交互",
        section_en: "Pin Live Text & Behavior",
        level: SettingLevel::Standard,
        kind: ControlKind::Toggle,
        domain: "capture",
        field_path: "pinAutoFitOversized",
        rpc_method: "capture.updateSettings",
        default_json: "true",
        label_key: "capture.pinAutoFitOversizedTitle",
        desc_key: "capture.pinAutoFitOversizedDesc",
        fallback_zh: "超大贴图自动适配屏幕",
        fallback_en: "Auto-Fit Oversized Pins to Screen",
        desc_fallback_zh: "剪贴板或本地图片原图超出当前屏幕工作区时，自动按 85% 比例缩放展示（区域截图原地贴图仍保持 1:1，底层原图 100% 无损）",
        desc_fallback_en: "Automatically scale oversized clipboard or local file images to fit 85% of the current monitor work area (in-place region captures stay 1:1; full-resolution source remains lossless)",
        keywords: "pinAutoFitOversized auto fit oversized pin scale 85% monitor screen chaoda tietu zidong shipei pingmu suofang 超大 贴图 自动适配 屏幕 缩放",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: &[],
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },
    def_choice!("cap-pin-mid", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Advanced, "capture", "pinMiddleClickAction", "capture.updateSettings", "\"reset_scale\"", PIN_MIDCLICK_CHOICES, "中键点击贴图动作", "Middle-Click Pin Action", "鼠标中键点击贴图时的快捷动作", "Action on middle-clicking a pin", "pin middle click close zhongjian guanbi jietu tietu 中键关闭 关闭截图"),
    def_toggle!("cap-pin-tb-ann", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Advanced, "capture", "pinToolbarShowAnnotate", "capture.updateSettings", "true", "悬停工具栏显示「标注」按钮", "Show Annotate Button", "贴图工具栏直出二次标注入口", "Show annotate button on pin toolbar", "pin toolbar annotate"),
    def_toggle!("cap-pin-tb-ocr", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Advanced, "capture", "pinToolbarShowOcr", "capture.updateSettings", "true", "悬停工具栏显示「OCR 识字」按钮", "Show OCR Button", "贴图工具栏直出全文识别入口", "Show OCR button on pin toolbar", "pin toolbar ocr"),
    def_toggle!("cap-pin-tb-tr", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Advanced, "capture", "pinToolbarShowTranslate", "capture.updateSettings", "true", "悬停工具栏显示「原位翻译」按钮", "Show Translate Button", "贴图工具栏直出译图覆盖入口", "Show translate button on pin toolbar", "pin toolbar translate"),
    def_toggle!("cap-ctx-pin", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Standard, "capture", "contextMenuPinImage", "capture.updateSettings", "false", "资源管理器图片右键「屏幕贴图」", "Explorer Right-Click \"Pin to Screen\"", "在文件管理器右键图片文件即可直接贴到屏幕置顶（默认关闭，纯当前用户注册，同类型启用多项时自动收进 Tools3000 子菜单）", "Add \"Pin to Screen\" to Explorer image right-click menu (off by default, per-user HKCU, auto-groups into a Tools3000 submenu when multiple items are enabled)", "contextMenuPinImage context menu pin image right click youjian caidan tupian tietu 右键菜单 图片 贴图 屏幕贴图 贴到屏幕 贴图到屏幕 贴到桌面"),
    def_choice!("cap-reg-key", "capture", "pin_region", "历史选区轮换", "Region History Cycling", SettingLevel::Advanced, "capture", "regionHistoryKey", "capture.updateSettings", "\"R\"", REGION_KEY_CHOICES, "截图时轮换历史选区按键", "Cycle Saved Regions Key", "截图状态按下此键快速切换历次框选区域", "Key to cycle through saved capture regions", "region history key"),
    def_int!("cap-reg-limit", "capture", "pin_region", "历史选区轮换", "Region History Cycling", SettingLevel::Advanced, "capture", "regionHistoryLimit", "capture.updateSettings", "10", 0, 50, 5, "", "自动记忆历史选区上限", "Max Recent Regions", "设为 0 仅保留手动置顶选区", "Number of recent regions to retain", "region history limit"),

    // Tab 3: recording（顶部录屏工作台已提供 3 模式直接开录，彻底去重冗余动作行）
    def_hotkey!("rec-hk-main", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Essential, "Record", "区域录屏快捷键", "Record Shortcut", "呼出录屏选区与参数悬浮栏", "Start/stop region screen recording", "record shortcut luping"),
    def_hotkey!("rec-hk-fs", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "Quick Fullscreen Record", "一键全屏速录快捷键", "Quick Fullscreen Record", "无需选区直接录制主屏，再按立即停止保存", "Instant fullscreen recording toggle", "fullscreen record"),
    def_hotkey!("rec-hk-pause", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "Record Pause", "录制暂停/继续快捷键", "Pause / Resume Record", "录屏过程中随时暂停与继续拼接", "Pause or resume active recording", "record pause"),
    def_hotkey!("rec-hk-snap", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Advanced, "Record Snapshot", "录屏途中无损抓帧快捷键", "Recording Snapshot Shortcut", "录制视频的同时即时抓取高清静态图片", "Capture still frame while recording", "record snapshot frame"),
    def_path!("rec-save-dir", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Essential, "recording", "saveDirectory", "recording.updateSettings", "打开目录", "录屏文件保存目录", "Recording Save Directory", "录像 MP4 / GIF / WebM 文件输出目录", "Output folder for recorded videos", "recording saveDirectory"),
    SettingDef {
        id: "rec-copy-clip",
        page_id: "capture",
        tab_id: "recording",
        section_zh: "录屏快捷键与编码",
        section_en: "Recording Shortcuts & Encoding",
        level: SettingLevel::Essential,
        kind: ControlKind::Toggle,
        domain: "recording",
        field_path: "copyToClipboard",
        rpc_method: "recording.updateSettings",
        default_json: "false",
        label_key: "recording.copyToClipboard",
        desc_key: "recording.copyToClipboardDesc",
        fallback_zh: "录屏完成自动复制视频文件到剪贴板",
        fallback_en: "Auto-Copy Video File to Clipboard",
        desc_fallback_zh: "录屏或演播室导出完成后自动复制视频文件到剪贴板 (CF_HDROP)，可直接 Ctrl+V 发送到微信、QQ、飞书",
        desc_fallback_en: "Automatically copy the saved video file (CF_HDROP) after recording or Studio export so you can paste it directly with Ctrl+V",
        keywords: "recording copyToClipboard copy clipboard video file hdrop wechat qq feishu fuzhi shipin",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: &[],
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },
    def_choice!("rec-format", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Essential, "recording", "format", "recording.updateSettings", "\"mp4_h264\"", REC_FORMAT_CHOICES, "录像编码格式", "Video Format", "H.264 兼容性最佳，H.265 体积更小，GIF 适合短演示", "Container and codec format", "recording format mp4 gif webm"),
    def_int!("rec-fps", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "recording", "fps", "recording.updateSettings", "30", 15, 60, 15, "FPS", "目标录制帧率", "Target Frame Rate", "演示推荐 30 FPS，流畅动效推荐 60 FPS", "Video frame rate", "recording fps"),
    def_int!("rec-bitrate", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Advanced, "recording", "bitrate", "recording.updateSettings", "8", 4, 32, 4, "Mbps", "视频编码码率", "Video Bitrate", "高分辨率屏幕建议 8~16 Mbps", "Video encoding bitrate", "recording bitrate")
        .with_dep("rec-format", DepCondition::NotEquals("gif"), DepUnmetBehavior::Hide, "GIF 动图格式无需设置视频码率", "GIF format does not use video bitrate"),
    def_choice!("rec-countdown", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "recording", "countdownSeconds", "recording.updateSettings", "3", REC_COUNTDOWN_CHOICES, "开录前倒计时", "Countdown Seconds", "0 表示立刻开始录制（可选 0 / 3 / 5 / 10 秒）", "Pre-recording countdown (0, 3, 5, or 10 seconds)", "countdown"),
    def_choice!("rec-gif-loop", "capture", "recording", "GIF 动图选项", "GIF Options", SettingLevel::Standard, "recording", "gifLoopCount", "recording.updateSettings", "0", GIF_LOOP_CHOICES, "GIF 循环播放策略", "GIF Loop Behavior", "默认无限循环播放，或设为仅播一次", "Loop GIF forever or play once", "gif loop count")
        .with_dep("rec-format", DepCondition::Equals("gif"), DepUnmetBehavior::Hide, "仅在录像编码格式设为 GIF 时生效", "Only active when recording format is GIF"),
    def_toggle!("rec-gif-prog", "capture", "recording", "GIF 动图选项", "GIF Options", SettingLevel::Standard, "recording", "gifShowProgressBar", "recording.updateSettings", "false", "GIF 底部嵌入播放进度条", "Show GIF Progress Bar", "在录制的 GIF 底部叠加纤细进度条方便观众掌握演示节奏", "Render sleek progress bar at bottom of GIF", "gif progress bar")
        .with_dep("rec-format", DepCondition::Equals("gif"), DepUnmetBehavior::Hide, "仅在录像编码格式设为 GIF 时生效", "Only active when recording format is GIF"),
    def_toggle!("rec-sys-audio", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Essential, "recording", "captureSystemAudio", "recording.updateSettings", "true", "录制电脑系统声音", "Capture System Audio", "同步录下扬声器播放的声音", "Record desktop system audio", "system audio wasapi loopback")
        .with_dep("rec-format", DepCondition::NotEquals("gif"), DepUnmetBehavior::Disable, "GIF 动图格式不包含音轨", "GIF format does not support audio tracks"),
    def_toggle!("rec-mic-audio", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Essential, "recording", "captureMicrophone", "recording.updateSettings", "false", "录制麦克风人声", "Capture Microphone", "同步录下麦克风讲解人声", "Record microphone input", "microphone audio")
        .with_dep("rec-format", DepCondition::NotEquals("gif"), DepUnmetBehavior::Disable, "GIF 动图格式不包含音轨", "GIF format does not support audio tracks"),
    def_toggle!("rec-voice-enh", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Advanced, "recording", "voiceEnhance", "recording.updateSettings", "true", "麦克风人声降噪增强", "Microphone Voice Enhancement", "抑制底噪与风扇环境音", "Suppress background noise", "voice enhance")
        .with_dep("rec-mic-audio", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启录制麦克风人声", "Enable microphone recording first"),
    def_toggle!("rec-cursor", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Standard, "recording", "includeCursor", "recording.updateSettings", "true", "录屏包含鼠标指针", "Include Cursor", "在录像中显示鼠标指针", "Show mouse cursor in video", "recording cursor"),
    def_toggle!("rec-clicks", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Standard, "recording", "showClickEffects", "recording.updateSettings", "false", "录制鼠标点击波纹高亮", "Show Click Effects", "讲解操作时突出展示每次点击位置", "Highlight mouse clicks in video", "recording clicks"),
    def_toggle!("rec-click-zoom", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Standard, "recording", "showClickZoom", "recording.updateSettings", "true", "点击时轻微脉冲缩放指针", "Click Cursor Pulse", "鼠标按下时给指针微幅弹性反馈增强视觉焦点", "Subtle cursor pulse feedback on click", "showClickZoom click pulse")
        .with_dep("rec-clicks", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启鼠标点击波纹高亮", "Enable click ripple highlight first"),
    def_toggle!("rec-keycast", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Standard, "recording", "includeKeycast", "recording.updateSettings", "true", "录制时自动联动开启按键回显", "Auto-Enable Keycast", "开录自动展示快捷键 HUD，停录自动恢复", "Automatically show Keycast during recording", "recording keycast"),
    def_toggle!("rec-hide-ind", "capture", "recording", "浮层捕获可见性", "Overlay Capture Visibility", SettingLevel::Standard, "recording", "hideIndicatorInCapture", "recording.updateSettings", "false", "录屏画面隐藏录制控制条与边框", "Hide Recording Bar & Border in Capture", "仅自己屏幕可见，在录屏、共享或第三方截图中自动隐身（测试阶段默认关闭，允许截取）", "Keep the recording control bar and frame visible on your screen while hiding them from recordings and third-party screenshots (off by default during testing)", "hide indicator recording bar border capture affinity 隐身 防捕获 录屏控制条")
        .with_i18n_keys("recording.hideIndicatorInCapture", "recording.hideIndicatorInCaptureDesc"),
    def_toggle!("cap-hide-annotator-tb", "capture", "recording", "浮层捕获可见性", "Overlay Capture Visibility", SettingLevel::Standard, "capture", "hideAnnotatorToolbarInCapture", "capture.updateSettings", "false", "截图/录屏时隐藏屏幕标注工具栏", "Hide Screen Annotator Toolbar in Capture", "仅隐藏屏幕标注悬浮工具栏，画板笔迹始终可见并正常录入视频或截图（默认关闭）", "Hide only the floating Screen Annotator toolbar from third-party capture while always keeping drawn ink visible (off by default)", "hideAnnotatorToolbarInCapture screen annotator toolbar capture affinity 屏幕标注 工具栏 隐身 防捕获")
        .with_i18n_keys("capture.hideAnnotatorToolbarInCapture", "capture.hideAnnotatorToolbarInCaptureDesc"),
    def_toggle!("cap-hide-gesture-trail", "capture", "recording", "浮层捕获可见性", "Overlay Capture Visibility", SettingLevel::Standard, "capture", "hideGestureTrailInCapture", "capture.updateSettings", "false", "截图/录屏时隐藏鼠标手势轨迹", "Hide Mouse Gesture Trail in Capture", "在录屏、共享或第三方截图中隐身鼠标手势轨迹与边缘热区提示（默认关闭）", "Exclude mouse gesture trails and hot-zone cues from recordings and third-party screenshots (off by default)", "hideGestureTrailInCapture mouse gesture trail hotzone capture affinity 鼠标手势 轨迹 隐身 防捕获")
        .with_i18n_keys("capture.hideGestureTrailInCapture", "capture.hideGestureTrailInCaptureDesc"),
    def_toggle!("cap-hide-capture-assist", "capture", "recording", "浮层捕获可见性", "Overlay Capture Visibility", SettingLevel::Standard, "capture", "hideCaptureAndAssistOverlaysInCapture", "capture.updateSettings", "false", "截图/录屏时隐藏截图工具栏与辅助浮层", "Hide Capture & Assist Overlays in Capture", "在录屏或第三方截图中隐身截图覆盖层/工具栏、快捷键提示卡、贴图工具条、按键回显与气泡提示（默认关闭）", "Exclude capture toolbars, shortcut hint cards, pin bars, Keycast, and toast popups from third-party screenshots and recordings (off by default)", "hideCaptureAndAssistOverlaysInCapture capture toolbar keycast toast pin bar shortcut hint capture affinity 截图工具栏 辅助浮层 隐身 防捕获")
        .with_i18n_keys("capture.hideCaptureAndAssistOverlaysInCapture", "capture.hideCaptureAndAssistOverlaysInCaptureDesc"),
    def_toggle!("rec-hide-desk", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Advanced, "recording", "hideDesktopIcons", "recording.updateSettings", "false", "录屏期间临时隐藏桌面图标", "Hide Desktop Icons", "呈现纯净演示桌面，停录自动还原", "Hide desktop icons while recording", "hide desktop icons"),
    def_toggle!("rec-hide-tb", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Advanced, "recording", "hideTaskbar", "recording.updateSettings", "false", "录屏期间临时隐藏任务栏", "Hide Taskbar", "避免暴露无关窗口标题，停录自动还原", "Hide taskbar while recording", "hide taskbar"),

    // Tab 4: studio
    def_toggle!("stu-mode", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Standard, "recording", "studioMode", "recording.updateSettings", "true", "启用演播室模式 (Studio Mode)", "Enable Studio Mode", "录制结束后进入美化画布、智能运镜与品牌水印工作流", "Enable auto-zoom, smooth cursor & canvas framing", "studio mode zoom"),
    def_toggle!("stu-zoom", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Standard, "recording", "studioAutoZoom", "recording.updateSettings", "true", "鼠标点击自动平滑推近镜头", "Auto-Zoom on Clicks", "根据操作焦点智能推近与拉远镜头", "Automatically zoom smoothly around clicks", "studio auto zoom")
        .with_dep("stu-mode", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用演播室模式", "Enable Studio Mode first"),
    def_toggle!("stu-typing-zoom", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Advanced, "recording", "typingAutoZoom", "recording.updateSettings", "false", "键盘打字输入时自动运镜聚焦", "Auto-Zoom on Typing", "在代码编辑器或表单连续输入时平滑推近光标输入区", "Automatically follow typing focus in Studio recordings", "typing auto zoom")
        .with_dep("stu-mode", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用演播室模式", "Enable Studio Mode first"),
    def_choice!("stu-zmode", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Advanced, "recording", "studioZoomMode", "recording.updateSettings", "1", STUDIO_ZOOM_MODE_CHOICES, "自动运镜模式", "Zoom Mode", "经典 2D 平滑缩放或 3D 透视景深", "2D smooth zoom or 3D perspective depth", "studio zoom mode")
        .with_dep("stu-mode", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用演播室模式", "Enable Studio Mode first"),
    def_toggle!("stu-smooth", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Advanced, "recording", "studioSmoothCursor", "recording.updateSettings", "true", "丝滑防抖光标轨迹重绘", "Smooth Cursor Motion", "消除鼠标移动抖动，呈现电影级顺滑光标", "Smooth out cursor jitter", "smooth cursor")
        .with_dep("stu-mode", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用演播室模式", "Enable Studio Mode first"),
    def_toggle!("stu-frame", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Advanced, "recording", "studioAutoFrame", "recording.updateSettings", "true", "自动圆角渐变画布包装", "Auto Canvas Framing", "为录屏自动套用高质感圆角与背景阴影", "Wrap recording in studio frame", "auto frame")
        .with_dep("stu-mode", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用演播室模式", "Enable Studio Mode first"),
    def_toggle!("stu-captions", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Advanced, "recording", "studioAutoCaptions", "recording.updateSettings", "false", "启用演播室自动字幕轨", "Enable Studio Auto-Captions", "为带麦克风讲解的演播室录屏生成字幕轨", "Generate caption tracks for Studio videos", "studio auto captions subtitle")
        .with_dep("stu-mode", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用演播室模式", "Enable Studio Mode first"),

    def_toggle!("stu-wm-cap", "capture", "studio", "截图企业溯源与品牌水印", "Screenshot Watermark Policy", SettingLevel::Standard, "capture", "watermarkEnabled", "capture.updateSettings", "false", "启用截图水印", "Enable Screenshot Watermark", "在保存或复制的截图中嵌入品牌文字、图片徽标或平铺溯源水印", "Apply watermark to screenshots", "watermark capture shuiyin")
        .with_lock("watermarkPolicyForced"),
    def_choice!("stu-wm-mode", "capture", "studio", "截图企业溯源与品牌水印", "Screenshot Watermark Policy", SettingLevel::Standard, "capture", "watermarkMode", "capture.updateSettings", "2", WATERMARK_MODE_CHOICES, "截图水印形态", "Watermark Mode", "选择图片徽标、角落文字或全图斜向平铺", "Logo image, corner text, or tiled", "watermark mode")
        .with_dep("stu-wm-cap", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图水印", "Enable Screenshot Watermark first")
        .with_lock("watermarkPolicyForced"),
    def_choice!("stu-wm-anchor", "capture", "studio", "截图企业溯源与品牌水印", "Screenshot Watermark Policy", SettingLevel::Standard, "capture", "watermarkAnchor", "capture.updateSettings", "3", WATERMARK_CAP_ANCHOR_CHOICES, "截图水印锚点位置", "Watermark Anchor", "选择单点图片或文字角标的停靠角落或正中", "Anchor corner for single-badge watermark", "watermark anchor")
        .with_dep("stu-wm-cap", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图水印", "Enable Screenshot Watermark first")
        .with_lock("watermarkPolicyForced"),
    def_text!("stu-wm-text", "capture", "studio", "截图企业溯源与品牌水印", "Screenshot Watermark Policy", SettingLevel::Standard, "capture", "watermarkText", "capture.updateSettings", "\"{user} · {host} · {date} {time}\"", "截图水印文字模板", "Watermark Text Template", "支持动态变量：{user} {host} {ip} {date} {time}", "Supports {user} {host} {ip} {date} {time}", "watermark text template")
        .with_dep("stu-wm-cap", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图水印", "Enable Screenshot Watermark first")
        .with_lock("watermarkPolicyForced"),
    def_float!("stu-wm-scale", "capture", "studio", "截图企业溯源与品牌水印", "Screenshot Watermark Policy", SettingLevel::Standard, "capture", "watermarkScale", "capture.updateSettings", "1.0", 35, 280, 10, "%", "截图水印缩放比例", "Watermark Scale", "调节水印缩放大小（35%~280%）", "Scale multiplier for screenshot watermark (35%-280%)", "watermark scale")
        .with_dep("stu-wm-cap", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图水印", "Enable Screenshot Watermark first")
        .with_lock("watermarkPolicyForced"),
    def_float!("stu-wm-opa", "capture", "studio", "截图企业溯源与品牌水印", "Screenshot Watermark Policy", SettingLevel::Standard, "capture", "watermarkOpacity", "capture.updateSettings", "0.14", 4, 100, 4, "%", "截图水印不透明度", "Watermark Opacity", "调节水印醒目程度（建议 12%~32%）", "Watermark opacity (12%-32% recommended)", "watermark opacity")
        .with_dep("stu-wm-cap", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图水印", "Enable Screenshot Watermark first")
        .with_lock("watermarkPolicyForced"),

    def_toggle!("stu-wm-rec", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkEnabled", "recording.updateSettings", "false", "启用演播室视频水印", "Enable Video Watermark", "为录制的演播室视频叠加品牌图片或文字水印", "Apply watermark to studio recordings", "studio watermark")
        .with_lock("studioWatermarkPolicyForced"),
    def_choice!("stu-wm-rec-mode", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkMode", "recording.updateSettings", "0", WATERMARK_MODE_CHOICES, "视频水印形态", "Video Watermark Mode", "选择图片徽标、角落文字或全图斜向平铺", "Logo image, corner text, or tiled", "studio watermark mode")
        .with_dep("stu-wm-rec", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用演播室视频水印", "Enable Studio Video Watermark first")
        .with_lock("studioWatermarkPolicyForced"),
    def_choice!("stu-wm-rec-anchor", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkAnchor", "recording.updateSettings", "3", WATERMARK_ANCHOR_CHOICES, "视频水印锚点位置", "Video Watermark Anchor", "选择演播室单点水印停靠位置或舞台自由定位", "Anchor corner for studio video watermark", "studio watermark anchor")
        .with_dep("stu-wm-rec", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用演播室视频水印", "Enable Studio Video Watermark first")
        .with_lock("studioWatermarkPolicyForced"),
    def_text!("stu-wm-rec-text", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkText", "recording.updateSettings", "\"{user} · {date} {time}\"", "视频水印文字模板", "Video Watermark Text Template", "支持动态变量：{user} {host} {ip} {date} {time}", "Supports {user} {host} {ip} {date} {time}", "studio watermark text")
        .with_dep("stu-wm-rec", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用演播室视频水印", "Enable Studio Video Watermark first")
        .with_lock("studioWatermarkPolicyForced"),
    def_float!("stu-wm-rec-scale", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkScale", "recording.updateSettings", "1.0", 35, 280, 10, "%", "视频水印缩放比例", "Video Watermark Scale", "调节视频水印缩放大小（35%~280%）", "Scale multiplier for video watermark (35%-280%)", "studio watermark scale")
        .with_dep("stu-wm-rec", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用演播室视频水印", "Enable Studio Video Watermark first")
        .with_lock("studioWatermarkPolicyForced"),
    def_float!("stu-wm-rec-opa", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkOpacity", "recording.updateSettings", "0.88", 4, 100, 4, "%", "视频水印不透明度", "Video Watermark Opacity", "调节视频水印透明度（默认 88%）", "Opacity for studio video watermark (default 88%)", "studio watermark opacity")
        .with_dep("stu-wm-rec", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用演播室视频水印", "Enable Studio Video Watermark first")
        .with_lock("studioWatermarkPolicyForced"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 文本识别与翻译 (ocr) — 3 页签全量真实 RPC (ocr.* + translate.*)
    // ═══════════════════════════════════════════════════════════════════════════
    def_hotkey!("ocr-hk-main", "ocr", "recognize", "文字识别 (OCR) 核心设置", "OCR Core Settings", SettingLevel::Essential, "OCR", "截屏文字识别快捷键", "OCR Capture Shortcut", "框选屏幕任意区域毫秒识别中英文、代码与表格", "Capture screen area for instant OCR", "ocr shortcut shibie"),
    def_choice!("ocr-engine", "ocr", "recognize", "文字识别 (OCR) 核心设置", "OCR Core Settings", SettingLevel::Essential, "ocr", "engine", "ocr.updateSettings", "\"auto\"", OCR_ENGINE_CHOICES, "OCR 识别引擎", "OCR Engine", "自动优先使用离线高精度 PP-OCRv6，未下载时自动降级系统 OCR", "Prefer offline PP-OCRv6 with Windows OCR fallback", "ocr engine ppocr windows"),
    def_choice!("ocr-compute-backend", "ocr", "recognize", "文字识别 (OCR) 核心设置", "OCR Core Settings", SettingLevel::Advanced, "ocr", "computeBackend", "ocr.updateSettings", "\"auto\"", OCR_COMPUTE_BACKEND_CHOICES, "离线 OCR 计算加速后端", "Offline OCR Compute Backend", "自动择优显卡或 CPU 加速，慢显卡自动切换 CPU", "Automatically picks fastest GPU or CPU backend", "ocr computeBackend gpu cpu directml slow coldstart jiasu houduan"),
    def_choice!("ocr-worker-idle", "ocr", "recognize", "文字识别 (OCR) 核心设置", "OCR Core Settings", SettingLevel::Advanced, "ocr", "workerIdleMinutes", "ocr.updateSettings", "-1", OCR_WORKER_IDLE_CHOICES, "离线 OCR 进程闲置退出时长", "OCR Worker Idle Timeout", "无识字请求后自动释放内存的等待时长，常驻可零延迟复用", "Idle wait before unloading OCR worker to free RAM", "ocr workerIdleMinutes idle timeout resident coldstart xianzhi changzhu"),
    def_choice!("ocr-win-lang", "ocr", "recognize", "文字识别 (OCR) 核心设置", "OCR Core Settings", SettingLevel::Standard, "ocr", "language", "ocr.updateSettings", "\"auto\"", OCR_WIN_LANG_CHOICES, "Windows 内置 OCR 识别语种", "Windows OCR Language", "使用 Windows 系统 OCR 引擎时优先匹配的语言包", "Preferred language pack for Windows built-in OCR", "ocr language windows")
        .with_dep("ocr-engine", DepCondition::NotEquals("ppocr_v4"), DepUnmetBehavior::Hide, "仅在使用 Windows 系统 OCR 时生效", "Only active when using Windows built-in OCR"),
    def_choice!("ocr-pres", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Standard, "ocr", "capturePresentation", "ocr.updateSettings", "\"workbench\"", OCR_PRES_CHOICES, "识别结果展示形态", "OCR Result Presentation", "选择工作台、悬浮窗或静默复制（按 Shift 点识字直拷）", "How OCR results appear (Shift+click OCR for silent copy)", "ocr presentation workbench silent shift"),
    def_choice!("ocr-inplace-style", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Advanced, "ocr", "inPlaceCanvasStyle", "ocr.updateSettings", "\"overlay\"", OCR_INPLACE_STYLE_CHOICES, "原位视图画布风格", "In-Place Canvas Style", "保留原图底色叠层或切换纯净白底清晰排版", "Overlay on original screenshot or clean canvas", "inPlaceCanvasStyle overlay clean")
        .with_dep("ocr-pres", DepCondition::NotEquals("silent_copy"), DepUnmetBehavior::Hide, "静默直写剪贴板模式不展示画布", "Silent copy mode does not display a canvas"),
    def_toggle!("ocr-copy", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Essential, "ocr", "copyResult", "ocr.updateSettings", "true", "识别完成后自动复制全文", "Auto-Copy OCR Result", "识别结果立刻写入系统剪贴板随时粘贴", "Automatically copy recognized text", "ocr copy result"),
    def_choice!("ocr-line-break-mode", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Standard, "ocr", "lineBreakMode", "ocr.updateSettings", "\"preserve\"", OCR_LINE_BREAK_MODE_CHOICES, "OCR 默认换行处理", "Default OCR Line Breaks", "控制复制识别结果时保留原行、合并段落或合并为单行", "Keep original lines, merge paragraphs, or join into one line", "ocr lineBreakMode paragraph merge single line huanhang duanluo"),
    def_toggle!("ocr-livetext", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Standard, "ocr", "liveTextOnPin", "ocr.updateSettings", "true", "贴图支持原位划词选字", "Live Text on Pins", "贴图后无需二次操作即可直接划选图片内文字", "Select text directly on pinned images", "liveText pin"),
    def_toggle!("ocr-remember-window-size", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Standard, "ocr", "rememberResultWindowSize", "ocr.updateSettings", "true", "记忆识别与翻译结果窗口尺寸", "Remember OCR & Translate Window Size", "自动记忆结果窗尺寸，双击标题栏恢复自适应并居中", "Remember window size; double-click title bar to reset and center", "rememberResultWindowSize window size ocr translate jiyi chuangkou chicun"),
    def_choice!("ocr-result-placement-mode", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Standard, "ocr", "resultWindowPlacementMode", "ocr.updateSettings", "\"remember\"", OCR_RESULT_PLACEMENT_CHOICES, "识别与翻译结果窗弹出位置", "OCR & Translate Window Position", "选择记住上次位置、始终居中或跟随选区展开", "Remember last position, always center, or open near selection", "resultWindowPlacementMode position center remember ocr translate weizhi juzhong jiyi fanyi chuangkou 位置 居中 记忆"),
    SettingDef {
        id: "ocr-ctx-image",
        page_id: "ocr",
        tab_id: "recognize",
        section_zh: "识文后行为与贴图选字",
        section_en: "Post-OCR Output",
        level: SettingLevel::Standard,
        kind: ControlKind::Toggle,
        domain: "ocr",
        field_path: "contextMenuOcrImage",
        rpc_method: "ocr.updateSettings",
        default_json: "false",
        label_key: "ocr.contextMenuOcrImageTitle",
        desc_key: "ocr.contextMenuOcrImageDesc",
        fallback_zh: "资源管理器图片右键「OCR 识别图片文字」",
        fallback_en: "Explorer Image Right-Click \"OCR Extract Text\"",
        desc_fallback_zh: "在图片文件右键菜单添加文字识别入口（默认关闭，纯当前用户注册，同类型启用多项时自动收进 Tools3000 子菜单）",
        desc_fallback_en: "Add OCR text extraction to Explorer image right-click menu (off by default, per-user HKCU, auto-groups into a Tools3000 submenu when multiple items are enabled)",
        keywords: "contextMenuOcrImage context menu explorer image right click ocr extract text youjian caidan tupian shibie wenzi 右键菜单 图片 OCR 识别 文字",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: &[],
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },

    def_hotkey!("tr-hk-open-win", "ocr", "translate", "划词与截屏翻译", "Selection & Capture Translate", SettingLevel::Essential, "Open Translator", "打开独立翻译窗口快捷键", "Open Translator Window Shortcut", "呼出多引擎翻译工作台，支持查词与生词本（默认 Alt+Shift+T）", "Open standalone translator with dictionary & vocab (Alt+Shift+T)", "open translator window standalone fanyi chuangkou alt+shift+t"),
    def_hotkey!("tr-hk-quick", "ocr", "translate", "划词与截屏翻译", "Selection & Capture Translate", SettingLevel::Essential, "Translate Selection", "划词 / 剪贴板翻译快捷键", "Translate Selection Shortcut", "选中任意文字一键呼出译文或翻译剪贴板文本", "Translate selected text or clipboard", "translate selection shortcut fanyi"),
    def_hotkey!("tr-hk-inplace", "ocr", "translate", "划词与截屏翻译", "Selection & Capture Translate", SettingLevel::Standard, "Translate In-Place", "无弹窗原位翻译替换选中文本", "Silent In-Place Translate", "选中输入框文字后按下，直接翻译并原位替换", "Translate selected text and replace it directly in place", "translate inplace replace selection fanyi"),
    def_hotkey!("tr-hk-zh-convert", "ocr", "translate", "划词与截屏翻译", "Selection & Capture Translate", SettingLevel::Standard, "Convert Chinese Script", "划词简繁互转快捷键（离线原位替换）", "Offline Chinese Script Convert Shortcut", "选中中文后一键离线简繁互转并原位替换（默认未绑定）", "Convert selected Chinese offline and replace in place", "zh convert chinese simplified traditional opencc jianfan fantizi jiantizi"),
    def_choice!("tr-zh-convert-profile", "ocr", "translate", "划词与截屏翻译", "Selection & Capture Translate", SettingLevel::Standard, "translate", "zhConvertProfile", "translate.updateSettings", "\"standard\"", ZH_CONVERT_PROFILE_CHOICES, "离线简繁转换标准", "Chinese Script Conversion Standard", "选择字形与地区惯用词标准（通用、台湾或香港）", "Choose regional variant for Simplified/Traditional conversion", "zhConvertProfile opencc s2t s2tw s2twp s2hk taiwan hongkong jianfan"),
    def_toggle!("tr-sel-icon", "ocr", "translate", "划词与输入体验增强", "Selection & Input Enhancements", SettingLevel::Standard, "translate", "selectionIconEnabled", "translate.updateSettings", "false", "划词后自动浮现小翻译图标", "Show Floating Translate Icon on Selection", "拖拽选中文本后在光标旁浮现图标，点击即刻翻译", "Show a subtle translate icon beside text selections", "selectionIconEnabled selection icon float huaci tubiao"),
    def_text!("tr-sel-blacklist", "ocr", "translate", "划词与输入体验增强", "Selection & Input Enhancements", SettingLevel::Standard, "translate", "selectionIconBlacklist", "translate.updateSettings", "\"Code.exe,devenv.exe,WindowsTerminal.exe,cmd.exe,powershell.exe,pwsh.exe\"", "划词浮标进程黑名单", "Selection Icon Process Blacklist", "用逗号分隔进程名，命中时不弹出划词翻译图标", "Comma-separated process names where the floating icon stays hidden", "selectionIconBlacklist blacklist exclude process heimingdan")
        .with_dep("tr-sel-icon", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启「划词后自动浮现小翻译图标」", "Enable floating translate icon on selection first"),
    def_toggle!("tr-triple-space", "ocr", "translate", "划词与输入体验增强", "Selection & Input Enhancements", SettingLevel::Standard, "translate", "tripleSpaceTranslateEnabled", "translate.updateSettings", "false", "输入框连按三下空格就地翻译替换", "Triple-Space In-Place Translate", "连按三下空格将当前句就地翻译替换，自动避让密码框", "Tap Space three times to translate in place; skips password fields", "tripleSpaceTranslateEnabled triple space inplace sanxia kongge fanyi"),
    def_choice!("tr-provider", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Standard, "translate", "provider", "translate.updateSettings", "\"openai\"", TR_PROVIDER_CHOICES, "默认翻译服务通道", "Default Translation Provider", "选择免费聚合、OpenAI 兼容、DeepL 或 Claude 通道", "Choose Auto Free, OpenAI Compatible, DeepL, or Claude", "translate provider free_auto openai deepl claude tongdao"),
    def_text!("tr-claude-url", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Standard, "translate", "claudeBaseUrl", "translate.updateSettings", "\"https://api.anthropic.com/v1\"", "Claude 接口地址", "Claude API Base URL", "默认官方地址，也支持兼容代理接口", "Defaults to official endpoint or your compatible proxy", "claudeBaseUrl claude anthropic url endpoint")
        .with_dep("tr-provider", DepCondition::Equals("claude"), DepUnmetBehavior::Hide, "仅在选用 Anthropic Claude 通道时生效", "Only active when Anthropic Claude provider is selected"),
    def_text!("tr-claude-model", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Standard, "translate", "claudeModel", "translate.updateSettings", "\"claude-3-5-haiku-latest\"", "Claude 模型名称", "Claude Model Name", "推荐 claude-3-5-haiku-latest 或 claude-sonnet-4", "Recommended: claude-3-5-haiku-latest or claude-sonnet-4", "claudeModel claude haiku sonnet model")
        .with_dep("tr-provider", DepCondition::Equals("claude"), DepUnmetBehavior::Hide, "仅在选用 Anthropic Claude 通道时生效", "Only active when Anthropic Claude provider is selected"),
    def_text!("tr-claude-key", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Standard, "translate", "claudeApiKey", "translate.updateSettings", "\"\"", "Claude API Key（本机加密）", "Claude API Key (Encrypted Locally)", "仅加密保存在本机，留空则保持已存密钥不变", "Encrypted locally; leave empty to keep saved key", "claudeApiKey claude key anthropic secret dpapi")
        .with_dep("tr-provider", DepCondition::Equals("claude"), DepUnmetBehavior::Hide, "仅在选用 Anthropic Claude 通道时生效", "Only active when Anthropic Claude provider is selected"),
    def_choice!("tr-prompt-preset", "ocr", "translate", "AI 翻译风格与专业术语表", "AI Style & Custom Glossary", SettingLevel::Standard, "translate", "promptPreset", "translate.updateSettings", "\"accurate\"", TR_PROMPT_PRESET_CHOICES, "AI 翻译场景风格预设", "AI Translation Style Preset", "控制 AI 翻译通道的语气、专业度与改写风格", "Control tone and specialization for AI translation channels", "promptPreset style accurate academic natural code polish custom fengge"),
    def_text!("tr-custom-prompt", "ocr", "translate", "AI 翻译风格与专业术语表", "AI Style & Custom Glossary", SettingLevel::Standard, "translate", "customSystemPrompt", "translate.updateSettings", "\"\"", "自定义翻译系统提示词 (System Prompt)", "Custom System Prompt", "当风格预设选择「自定义提示词」时生效，用于定制领域背景、格式要求或输出规则", "Active when style preset is set to Custom; define domain instructions or output constraints", "customSystemPrompt prompt system instruction zidingyi tishici")
        .with_dep("tr-prompt-preset", DepCondition::Equals("custom"), DepUnmetBehavior::Hide, "仅当 AI 翻译风格设为「自定义提示词」时生效", "Only active when AI style preset is set to Custom"),
    def_text!("tr-glossary", "ocr", "translate", "AI 翻译风格与专业术语表", "AI Style & Custom Glossary", SettingLevel::Standard, "translate", "glossaryText", "translate.updateSettings", "\"\"", "专业术语表（每行：原词 = 译词）", "Custom Glossary (One Per Line: Source = Target)", "强制 AI 通道按指定译法统一专业名词，例如：Workspace = 工作区", "Enforce consistent domain terminology in AI translations, e.g. Workspace = Project Space", "glossaryText glossary terminology dictionary shuyubiao"),
    def_choice!("tr-target", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Essential, "translate", "targetLang", "translate.updateSettings", "\"zh-Hans\"", TR_LANG_CHOICES, "第一目标语言", "Primary Target Language", "外语内容默认翻译为此语言", "Default target language", "target language"),
    def_choice!("tr-secondary", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Standard, "translate", "secondaryTargetLang", "translate.updateSettings", "\"en\"", TR_LANG_CHOICES, "反向互译第二语言", "Secondary Target Language", "当原文已是第一语言时自动互译为此语言", "Reverse target language when source matches primary", "secondary language"),
    def_choice!("tr-pres", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Standard, "translate", "capturePresentation", "translate.updateSettings", "\"ephemeral\"", TR_PRES_CHOICES, "截屏翻译展示形态", "Capture Translation Mode", "悬浮译文窗、对照工作台或贴图原位译图覆盖", "Presentation mode for screenshot translation", "translate presentation"),
    def_int!("tr-timeout", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Advanced, "translate", "timeoutSec", "translate.updateSettings", "15", 3, 60, 3, "s", "网络请求超时时间", "Request Timeout", "使用自定义 API 或本地大模型时可适当调大（3~60 秒）", "Translation HTTP timeout (3-60s)", "translate timeout"),

    def_choice!("ocr-tier", "ocr", "models", "模型精度档位与语种扩展", "Model Accuracy & Script Mode", SettingLevel::Standard, "ocr", "modelTier", "ocr.updateSettings", "\"mobile\"", OCR_TIER_CHOICES, "PP-OCR 推理精度档位", "PP-OCR Accuracy Tier", "Mobile 轻量极速；Server 精修版对复杂排版与小字更准", "Choose Mobile fast or Server high-accuracy", "ocr tier mobile server"),
    def_choice!("ocr-script-mode", "ocr", "models", "模型精度档位与语种扩展", "Model Accuracy & Script Mode", SettingLevel::Standard, "ocr", "scriptMode", "ocr.updateSettings", "\"auto\"", OCR_SCRIPT_MODE_CHOICES, "额外小语种识别路由模式", "Script Recognition Mode", "安装对应语言包后可针对韩/俄/阿/泰文本精准路由识别模型", "Route OCR to installed Korean/Cyrillic/Arabic/Thai pack", "ocr scriptMode korean cyrillic arabic thai"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 历史剪贴板 (clipboard) — 2 页签 (behavior / privacy)，模块总启停收归「功能模块」
    //    说明：排除监听进程由 privacy 页签工作台统一 Tag Chips 渲染，彻底去重裸逗号输入框
    // ═══════════════════════════════════════════════════════════════════════════
    // Tab 1: behavior（常规与行为）
    def_hotkey!("clip-hk-main", "clipboard", "behavior", "呼出与快捷触发", "Activation & Shortcuts", SettingLevel::Essential, "Toggle Clipboard", "呼出历史剪贴板快捷键", "Open Clipboard Shortcut", "支持绑定 Win+V 直接接管系统剪贴板", "Open clipboard history (supports Win+V)", "clipboard hotkey alt+v win+v"),

    def_hotkey!("clip-hk-qrec", "clipboard", "behavior", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Standard, "Toggle Paste Queue Recording", "第一步：开启/停止队列连续录制", "Step 1: Toggle Queue Recording", "录制态下每次 Ctrl+C 自动按顺序入队，方便连续摘录多条内容", "Record consecutive copies into queue", "paste queue record"),
    def_hotkey!("clip-hk-qpaste", "clipboard", "behavior", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Standard, "Paste Queue Next", "第二步：顺序粘贴队列下一项", "Step 2: Paste Queue Next", "按入队先后顺序依次粘贴多条记录（批量填表神器）", "Paste next queued item in order", "paste queue next alt+q"),
    def_hotkey!("clip-hk-qfill", "clipboard", "behavior", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Advanced, "Paste Queue Auto-Fill Tab", "第三步：一键 Tab 连续自动填表", "Step 3: Auto-Fill with Tab", "自动执行「粘贴 -> Tab -> 粘贴下一项」一次填完整张表单", "Auto paste + Tab across form fields", "paste queue autofill"),
    def_toggle!("clip-q-hijack", "clipboard", "behavior", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Standard, "clipboard", "pasteQueueHijackCtrlV", "clipboard.updateSettings", "false", "队列激活时自动接管 Ctrl+V", "Hijack Ctrl+V While Queue Active", "直接连按 Ctrl+V 即可顺序吐出队列内容", "Press Ctrl+V repeatedly to paste queue items", "paste queue ctrl+v"),
    def_toggle!("clip-q-overlay", "clipboard", "behavior", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Standard, "clipboard", "pasteQueueShowOverlay", "clipboard.updateSettings", "true", "显示悬浮队列进度胶囊", "Show Queue Progress Capsule", "在屏幕边缘温和提示当前剩余队列条数与下一项", "Show floating queue status badge", "paste queue overlay"),
    def_int!("clip-q-delay", "clipboard", "behavior", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Advanced, "clipboard", "pasteQueueTabDelayMs", "clipboard.updateSettings", "65", 25, 500, 25, "ms", "自动填表 Tab 切换间隔", "Auto-Fill Tab Delay", "适配响应较慢的网页表单或 ERP 系统", "Delay between Tab keystrokes", "paste queue delay"),

    def_toggle!("clip-autopaste", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Essential, "clipboard", "autoPaste", "clipboard.updateSettings", "true", "选中条目后自动发送粘贴 (Ctrl+V)", "Auto-Paste on Select", "关闭则仅写入系统剪贴板不自动粘贴", "Automatically paste into target app", "autoPaste"),
    def_toggle!("clip-plain", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "plainTextByDefault", "clipboard.updateSettings", "false", "默认以纯文本格式粘贴", "Plain Text by Default", "自动剥离富文本字体颜色与排版格式", "Strip rich formatting by default", "plainText"),
    def_toggle!("clip-hide-blur", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Essential, "clipboard", "hideOnBlur", "clipboard.updateSettings", "true", "点击窗口外部自动隐藏", "Auto-Hide on Blur", "未置顶时点击其他窗口即收起面板", "Hide popup when clicking outside", "hideOnBlur"),
    def_toggle!("clip-hide-paste", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Essential, "clipboard", "hideOnPaste", "clipboard.updateSettings", "true", "粘贴完成后自动关闭面板", "Hide After Paste", "连续批量粘贴时可关闭此项", "Dismiss popup after pasting", "hideOnPaste"),
    def_toggle!("clip-hide-pin", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "hideOnPin", "clipboard.updateSettings", "true", "贴图到屏幕后自动关闭面板", "Hide After Pin to Screen", "关闭后可连续把多条历史图片或文本贴到屏幕对照", "Keep clipboard open while pinning multiple items to screen", "hideOnPin pin tietu keep open 贴图 关闭"),
    def_toggle!("clip-dedup", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "dedupEnabled", "clipboard.updateSettings", "true", "自动去重并置顶最新复制", "Auto-Deduplicate & Promote Latest Copy", "重复复制相同内容时自动合并并置顶至第一顺位", "Merge duplicate copies and promote to the top", "dedupEnabled dedup duplicate top quchong zhiding"),
    def_toggle!("clip-promote-paste", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "promoteOnPaste", "clipboard.updateSettings", "false", "从历史面板粘贴后置顶该项", "Promote Item on Paste", "粘贴旧记录后自动将其移至顶部，方便连续复用", "Move pasted item to top of history for quick reuse", "promoteOnPaste promote paste top zhiding fuyong"),
    def_toggle!("clip-keep-drag", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Advanced, "clipboard", "keepOpenAfterDrag", "clipboard.updateSettings", "true", "拖拽移动面板后保持打开", "Keep Open After Drag", "拖动面板微调位置后不因焦点抖动误关闭", "Prevent closing after dragging clipboard window", "keepOpenAfterDrag"),
    def_toggle!("clip-single-click", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Advanced, "clipboard", "singleClickPaste", "clipboard.updateSettings", "false", "单击条目直接粘贴（免双击）", "Single-Click to Paste", "开启后鼠标单击列表条目即刻粘贴", "Paste immediately on single click", "singleClickPaste"),
    def_toggle!("clip-focus-search", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "autoFocusSearchOnShow", "clipboard.updateSettings", "false", "呼出时自动聚焦顶部搜索框", "Auto-Focus Search on Open", "打开面板瞬间直接打字筛选（100% 兼容中文输入法）", "Focus search input on open", "autoFocusSearchOnShow"),
    def_toggle!("clip-hide-pin-other", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Advanced, "clipboard", "hidePinnedInOtherCategories", "clipboard.updateSettings", "false", "在非「置顶」分类中隐藏已置顶条目", "Hide Pinned in Other Categories", "保持文本/图片等常规分类列表更清爽不重复", "Avoid repeating pinned entries inside other tabs", "hidePinnedInOtherCategories"),
    def_toggle!("clip-preview-pane", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "showPreviewPane", "clipboard.updateSettings", "true", "默认显示右侧详情栏", "Show Side Preview Pane", "开启双栏展示详情，关闭自动切为单栏并记忆宽度", "Show side detail pane; off switches to single column", "showPreviewPane")
        .with_dep("clip-minimal", DepCondition::Falsy, DepUnmetBehavior::Disable, "极简单列紧凑模式会收起右侧预览栏", "Minimal single-column mode collapses the side preview pane"),
    def_choice!("clip-hover-preview", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "hoverPreviewMode", "clipboard.updateSettings", "\"single_only\"", CLIP_HOVER_PREVIEW_CHOICES, "悬停放大预览浮窗", "Hover Quick Preview Popup", "悬停大图、长文本或文件条目时在窗外展开高清预览", "Show frameless preview popup when hovering images or long items", "hoverPreviewMode hover preview image"),
    def_toggle!("clip-minimal", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Advanced, "clipboard", "minimalMode", "clipboard.updateSettings", "false", "极简单列紧凑模式", "Minimal Single-Column Mode", "收起冗余装饰与预览区，适合小屏极速单手选贴", "Compact single-column list mode", "minimalMode"),
    def_choice!("clip-density", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "listDensity", "clipboard.updateSettings", "\"comfortable\"", CLIP_DENSITY_CHOICES, "列表排版密度", "List Density", "在宽松卡片、标准双行与紧凑单行之间切换", "Switch between comfortable, standard, and compact rows", "listDensity"),
    def_toggle!("clip-density-per-cat", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "rememberDensityPerCategory", "clipboard.updateSettings", "false", "按分类独立记忆列表密度", "Remember List Density Per Category", "各分类独立记忆密度偏好，关闭则全局共用统一密度", "Remember list density separately per category", "rememberDensityPerCategory listDensity category fenlan midu jiyi"),

    def_choice!("clip-pos-mode", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Standard, "clipboard", "windowPositionMode", "clipboard.updateSettings", "\"follow_mouse\"", CLIP_POS_CHOICES, "窗口弹出位置策略", "Window Placement Mode", "跟随光标弹出、屏幕居中、记住上次拖拽位置或固定绝对坐标", "Open near cursor, centered on screen, at last dragged position, or at fixed coordinates", "windowPositionMode follow_mouse center remember_last fixed 跟随光标 屏幕居中 记住上次 固定坐标")
        .with_i18n_keys("", "clipboard.posModeDesc"),
    def_int!("clip-win-w", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Standard, "clipboard", "windowWidthDip", "clipboard.updateSettings", "760", 380, 2400, 20, "px", "面板弹出宽度", "Popup Width", "设定历史剪贴板弹窗宽度（380~2400 px），修改后立即生效", "Set clipboard popup width (380-2400 px); applies immediately", "windowWidthDip width kuandu 宽度 固定尺寸")
        .with_i18n_keys("clipboard.popupWidthTitle", "clipboard.popupWidthDesc"),
    def_int!("clip-win-h", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Standard, "clipboard", "windowHeightDip", "clipboard.updateSettings", "560", 360, 1600, 20, "px", "面板弹出高度", "Popup Height", "设定历史剪贴板弹窗高度（360~1600 px），修改后立即生效", "Set clipboard popup height (360-1600 px); applies immediately", "windowHeightDip height gaodu 高度 固定尺寸")
        .with_i18n_keys("clipboard.popupHeightTitle", "clipboard.popupHeightDesc"),
    def_int!("clip-fixed-x", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Standard, "clipboard", "fixedX", "clipboard.updateSettings", "0", -16000, 16000, 10, "px", "固定模式水平坐标 X", "Fixed X Coordinate", "选择「固定坐标」定位模式时的屏幕绝对 X 坐标", "Absolute screen X coordinate in fixed placement mode", "fixedX clipboard anchor")
        .with_dep("clip-pos-mode", DepCondition::Equals("fixed"), DepUnmetBehavior::Hide, "仅在「固定坐标」定位模式下生效", "Only active in 'Fixed' placement mode"),
    def_int!("clip-fixed-y", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Standard, "clipboard", "fixedY", "clipboard.updateSettings", "0", -16000, 16000, 10, "px", "固定模式垂直坐标 Y", "Fixed Y Coordinate", "选择「固定坐标」定位模式时的屏幕绝对 Y 坐标", "Absolute screen Y coordinate in fixed placement mode", "fixedY clipboard anchor")
        .with_dep("clip-pos-mode", DepCondition::Equals("fixed"), DepUnmetBehavior::Hide, "仅在「固定坐标」定位模式下生效", "Only active in 'Fixed' placement mode"),
    def_toggle!("clip-lock-bounds", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Standard, "clipboard", "lockWindowBounds", "clipboard.updateSettings", "false", "固定弹窗尺寸（固定模式同步锁位置）", "Lock Popup Size (and Fixed Position)", "保持弹窗宽高严格固定，防止误拉缩放或切栏变宽；固定坐标模式下同时禁止拖移位置", "Keep popup width and height strictly fixed against accidental resize or pane-toggle drift; also prevents dragging in Fixed mode", "lockWindowBounds fixed size lock 固定尺寸 锁定")
        .with_i18n_keys("clipboard.lockSizeAndBoundsTitle", "clipboard.lockSizeAndBoundsDesc"),

    // Tab 2: privacy（数据与隐私）
    def_int!("clip-max-items", "clipboard", "privacy", "数据保留与容量策略", "Data Retention & Limits", SettingLevel::Essential, "clipboard", "maxItems", "clipboard.updateSettings", "5000", 0, 1_000_000, 500, "", "历史记录保留最大条数（0 为无限制）", "Max History Items (0 = Unlimited)", "基于 SQLite WAL + FTS5 索引，支持 0（无限制）或 20~1,000,000 条（默认 5,000），置顶条目不受上限淘汰", "SQLite WAL + FTS5 storage supports 0 (Unlimited) or 20-1,000,000 items (default 5,000); pinned items are always exempt", "maxItems 5000 1000000 unlimited wuxianzhi 无限制 100万 容量 上限")
        .with_i18n_keys("clipboard.maxItemsTitle", "clipboard.maxItemsDesc"),
    def_int!("clip-max-days", "clipboard", "privacy", "数据保留与容量策略", "Data Retention & Limits", SettingLevel::Standard, "clipboard", "maxDays", "clipboard.updateSettings", "30", 0, 3650, 5, "d", "自动过期天数（0 为永久）", "Retention Days (0=Forever)", "超期未置顶记录将自动清理（默认 30 天）", "Auto-expire items older than N days", "maxDays"),
    def_int!("clip-trash-days", "clipboard", "privacy", "数据保留与容量策略", "Data Retention & Limits", SettingLevel::Standard, "clipboard", "trashRetentionDays", "clipboard.updateSettings", "7", 0, 30, 1, "d", "回收站保留天数（0 为关闭）", "Recycle Bin Retention Days (0=Off)", "删除的记录先移入回收站并按期清理（设 0 直接删除）", "Keep deleted items in Recycle Bin before purging (0 = off)", "trashRetentionDays trash recycle bin undo huishouzhan"),
    def_toggle!("clip-cap-img", "clipboard", "privacy", "媒体与文件捕获范围", "Media & File Capture", SettingLevel::Standard, "clipboard", "captureImages", "clipboard.updateSettings", "true", "捕获并缩略保存剪贴板图片", "Capture Images", "支持图片快速预览与一键贴图", "Save copied images into history", "captureImages"),
    def_int!("clip-max-img", "clipboard", "privacy", "媒体与文件捕获范围", "Media & File Capture", SettingLevel::Standard, "clipboard", "maxImageMb", "clipboard.updateSettings", "16", 1, 64, 1, "MB", "单张图片捕获体积上限", "Max Image Size", "超过上限的超大图将跳过落盘以保护磁盘空间", "Skip images larger than limit", "maxImageMb")
        .with_dep("clip-cap-img", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启捕获剪贴板图片", "Enable image capture first"),
    def_int!("clip-max-img-storage", "clipboard", "privacy", "媒体与文件捕获范围", "Media & File Capture", SettingLevel::Standard, "clipboard", "maxImageStorageMb", "clipboard.updateSettings", "1024", 0, 51200, 128, "MB", "图片磁盘配额上限（0 为无限制）", "Image Storage Disk Quota (0 = Unlimited)", "剪贴板图片总占用超过配额时自动按最旧 LRU 淘汰非置顶图片，防止无限历史占满系统盘（默认 1024 MB）", "Automatically evicts oldest unpinned images (LRU) when total image storage exceeds quota to protect disk space (default 1024 MB)", "maxImageStorageMb image storage quota disk limit tupian peie cipankongjian 图片 配额 磁盘")
        .with_i18n_keys("clipboard.maxImageStorageMbTitle", "clipboard.maxImageStorageMbDesc")
        .with_dep("clip-cap-img", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启捕获剪贴板图片", "Enable image capture first"),
    def_toggle!("clip-cap-files", "clipboard", "privacy", "媒体与文件捕获范围", "Media & File Capture", SettingLevel::Standard, "clipboard", "captureFiles", "clipboard.updateSettings", "true", "捕获复制的文件路径列表", "Capture Copied Files", "记录从文件管理器 Ctrl+C 的文件列表", "Track copied file paths", "captureFiles"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 5. 鼠标手势 (gesture) — 3 页签全量真实 RPC (gesture.updateSettings)
    //    说明：模块总启停统一收归「功能模块」单一事实源；
    //    Tab `rules` 纯粹呈现左右 Master-Detail 作用目标与手势规则工作台；
    //    全局避让、兼容性护栏与防误触参数聚合至 Tab `algorithm`（防误触与兼容）。
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("gst-trail-vis", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Essential, "gesture", "trailVisible", "gesture.updateSettings", "true", "绘制手势轨迹线条", "Show Gesture Trail", "拖动鼠标时在屏幕上实时渲染平滑抗锯齿霓虹轨迹", "Render smooth anti-aliased gesture stroke", "trailVisible"),
    def_choice!("gst-trail-cmode", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Standard, "gesture", "trailColorMode", "gesture.updateSettings", "\"auto\"", GESTURE_TRAIL_COLOR_MODE_CHOICES, "轨迹配色模式", "Trail Color Mode", "智能适应当前深浅背景高对比度，或使用下方自定义颜色", "Auto contrast or custom stroke color", "trailColorMode auto custom")
        .with_dep("gst-trail-vis", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启绘制手势轨迹线条", "Enable Show Gesture Trail first"),
    def_color!("gst-trail-col", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Standard, "gesture", "trailColor", "gesture.updateSettings", "\"#3B82F6\"", "自定义轨迹颜色", "Trail Color", "选择轨迹主色调（支持一键色盘或 HEX）", "Custom gesture trail color", "trailColor")
        .with_dep("gst-trail-cmode", DepCondition::Equals("custom"), DepUnmetBehavior::Hide, "仅在自定义轨迹配色模式下生效", "Only active in Custom Color mode"),
    def_float!("gst-trail-w", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Standard, "gesture", "trailWidth", "gesture.updateSettings", "2.5", 100, 1200, 50, "px", "轨迹线条粗细", "Trail Width", "控制轨迹线条的物理宽度（1.0 ~ 12.0 px）", "Stroke thickness (1.0 - 12.0 px)", "trailWidth")
        .with_dep("gst-trail-vis", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启绘制手势轨迹线条", "Enable Show Gesture Trail first"),
    def_choice!("gst-trail-outline", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Advanced, "gesture", "trailOutlineWidth", "gesture.updateSettings", "1.5", GESTURE_OUTLINE_CHOICES, "轨迹外描边宽度", "Trail Outline Width", "在浅色或复杂背景上增强手势轨迹轮廓辨识度", "Outline thickness around gesture trail", "trailOutlineWidth")
        .with_dep("gst-trail-vis", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启绘制手势轨迹线条", "Enable Show Gesture Trail first"),
    def_toggle!("gst-hint", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Essential, "gesture", "showActionHint", "gesture.updateSettings", "true", "实时显示当前识别动作浮标", "Show Live Action HUD", "划动过程中实时预览即将执行的动作名称", "Show matched action label while gesturing", "showActionHint"),
    def_choice!("gst-hud-pos", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Standard, "gesture", "hudPosition", "gesture.updateSettings", "\"bottom\"", GESTURE_HUD_POS_CHOICES, "动作浮标显示位置", "Action HUD Position", "选择手势识别浮标的停靠位置：底部经典、屏幕居中或跟随光标", "Choose where the live action label HUD appears during gestures", "hudPosition hud position bottom center cursor")
        .with_dep("gst-hint", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启实时显示当前识别动作浮标", "Enable Show Live Action HUD first"),
    def_toggle!("gst-vol-snd", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Advanced, "gesture", "volumeFeedbackSound", "gesture.updateSettings", "false", "边缘滚轮调音量提示音", "Volume Feedback Sound", "使用屏幕边缘滚轮调节系统音量时播放轻柔提示音", "Play sound when adjusting volume via edge wheel", "volume sound"),
    def_toggle!("gst-fade", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Advanced, "gesture", "trailFadeEnabled", "gesture.updateSettings", "true", "松键后轨迹渐隐消散动效", "Trail Fade-Out Effect", "释放鼠标键后轨迹平滑淡出", "Smoothly fade stroke on release", "trailFadeEnabled")
        .with_dep("gst-trail-vis", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启绘制手势轨迹线条", "Enable Show Gesture Trail first"),

    def_toggle!("gst-bypass-fs", "gesture", "algorithm", "全局避让与兼容护栏", "Global Bypass & Compatibility", SettingLevel::Essential, "gesture", "autoBypassFullscreen", "gesture.updateSettings", "true", "全屏应用自动避让手势", "Auto-Bypass Fullscreen", "游戏与全屏视频中自动放行原始鼠标操作", "Disable gestures in fullscreen apps", "gesture fullscreen"),
    def_toggle!("gst-pro-cad", "gesture", "algorithm", "全局避让与兼容护栏", "Global Bypass & Compatibility", SettingLevel::Essential, "gesture", "autoBypassProRightClickApps", "gesture.updateSettings", "true", "CAD / 3D 专业软件自动让位右键", "Auto-Bypass CAD/3D Right-Click", "在 AutoCAD / SolidWorks / Blender / KiCad 等中自动放行原生右键视角旋转", "Yield right-click orbit in pro CAD/3D apps", "cad 3d blender solidworks"),
    SettingDef {
        id: "gst-close-tab-policy",
        page_id: "gesture",
        tab_id: "algorithm",
        section_zh: "全局避让与兼容护栏",
        section_en: "Global Bypass & Compatibility",
        level: SettingLevel::Essential,
        kind: ControlKind::Choice,
        domain: "gesture",
        field_path: "closeTabFallbackPolicy",
        rpc_method: "gesture.updateSettings",
        default_json: "\"passthrough\"",
        label_key: "gesture.closeTabFallbackPolicy",
        desc_key: "gesture.closeTabFallbackPolicyDesc",
        fallback_zh: "关闭标签页手势策略",
        fallback_en: "Close-Tab Gesture Policy",
        desc_fallback_zh: "默认仅透传 Ctrl+W 保障多标签应用安全不误关整窗；选择「智能关闭」后，非多标签普通窗口将直接关闭窗口，单个应用例外也可在「应用规则」中单独覆盖",
        desc_fallback_en: "Defaults to safe Ctrl+W passthrough so multi-tab apps never close the entire window; Smart Close closes non-tabbed windows directly, and per-app exceptions can still be overridden in App Rules",
        keywords: "closeTabFallbackPolicy close tab smart close smart_close passthrough ctrl+w 关闭标签页 智能关闭 关闭窗口 单窗口 多标签 应用规则",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: GESTURE_CLOSE_TAB_POLICY_CHOICES,
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },
    def_choice!("gst-bypass-mod", "gesture", "algorithm", "全局避让与兼容护栏", "Global Bypass & Compatibility", SettingLevel::Standard, "gesture", "bypassModifier", "gesture.updateSettings", "\"none\"", GESTURE_BYPASS_MOD_CHOICES, "按住修饰键临时放行单次手势", "Hold Modifier to Bypass Gesture", "按住指定修饰键拖动鼠标时临时放行单次原生操作，松开后自动恢复", "Temporarily bypass mouse gestures for a single drag while holding this modifier", "bypassModifier alt shift ctrl bypass modifier"),
    def_toggle!("gst-rocker", "gesture", "algorithm", "全局避让与兼容护栏", "Global Bypass & Compatibility", SettingLevel::Standard, "gesture", "enableRockerGestures", "gesture.updateSettings", "true", "启用双键摇杆手势（按住右键点左键 / 按住左键点右键）", "Enable Rocker Gestures (R+LClick / L+RClick)", "无需移动光标，按住一侧鼠标键同时轻点另一侧按键即可毫秒触发绑定的摇杆手势", "Trigger bound rocker gestures by holding one mouse button and clicking the other", "enableRockerGestures rocker RButton+LClick LButton+RClick RButton+MClick LButton+MClick"),
    def_hotkey!("gst-hk-pause", "gesture", "algorithm", "全局避让与兼容护栏", "Global Bypass & Compatibility", SettingLevel::Standard, "Pause Gestures", "暂停 / 恢复手势快捷键", "Pause Gestures Shortcut", "临时暂停鼠标手势，再按恢复", "Temporarily pause mouse gestures", "pause gesture hotkey"),
    def_choice!("gst-injected", "gesture", "algorithm", "全局避让与兼容护栏", "Global Bypass & Compatibility", SettingLevel::Advanced, "gesture", "injectedMousePolicy", "gesture.updateSettings", "\"auto\"", INJECTED_MOUSE_CHOICES, "虚拟机 / 远控鼠标事件策略", "VM / RDP Injected Mouse Policy", "自动兼容 VMware/VirtualBox/Hyper-V/RDP 虚拟光标同时防自环", "Handle injected pointer events in VMs & RDP", "vm vmware rdp injectedMousePolicy"),
    def_toggle!("gst-loop-vd", "gesture", "algorithm", "全局避让与兼容护栏", "Global Bypass & Compatibility", SettingLevel::Advanced, "gesture", "loopVirtualDesktop", "gesture.updateSettings", "true", "切换虚拟桌面首尾循环", "Loop Virtual Desktops", "切到最后一个桌面继续右切时自动回到第一个", "Wrap around virtual desktop switching", "virtual desktop loop"),
    def_choice!("gst-web-eng", "gesture", "algorithm", "全局避让与兼容护栏", "Global Bypass & Compatibility", SettingLevel::Advanced, "gesture", "webSearchEngine", "gesture.updateSettings", "\"bing\"", WEB_SEARCH_CHOICES, "手势「网页搜索选中文字」默认引擎", "Default Web Search Engine", "触发内置网页搜索动作时打开的搜索引擎", "Search engine used by Web Search command", "web search bing google baidu"),

    def_toggle!("gst-scribble", "gesture", "algorithm", "防误触与中途反悔机制", "Anti-Mistouch & Cancel", SettingLevel::Standard, "gesture", "enableScribbleCancel", "gesture.updateSettings", "true", "乱画来回涂抹立即取消手势", "Scribble to Cancel", "划错方向时来回晃动鼠标即刻作废本次手势", "Cancel gesture by scribbling back and forth", "scribble cancel"),
    def_toggle!("gst-pause-cancel", "gesture", "algorithm", "防误触与中途反悔机制", "Anti-Mistouch & Cancel", SettingLevel::Standard, "gesture", "pauseCancelEnabled", "gesture.updateSettings", "true", "停顿静止超时自动取消", "Pause-to-Cancel", "按住不动超过阈值即自动放弃本次手势", "Cancel gesture if cursor stays still", "pause cancel"),
    def_int!("gst-pause-ms", "gesture", "algorithm", "防误触与中途反悔机制", "Anti-Mistouch & Cancel", SettingLevel::Standard, "gesture", "pauseCancelMs", "gesture.updateSettings", "700", 400, 2000, 50, "ms", "静止反悔超时阈值", "Pause Cancel Threshold", "停顿超过该毫秒数自动取消（默认 700 ms）", "Milliseconds before pause cancel", "pauseCancelMs")
        .with_dep("gst-pause-cancel", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启停顿静止超时自动取消", "Enable Pause-to-Cancel first"),
    def_choice!("gst-init-timeout", "gesture", "algorithm", "防误触与中途反悔机制", "Anti-Mistouch & Cancel", SettingLevel::Advanced, "gesture", "initialTimeoutMs", "gesture.updateSettings", "0", GESTURE_INIT_TIMEOUT_CHOICES, "按下后初始静止超时放行", "Initial Hold Timeout", "按下触发键后若在此时间内未移动则还原为原生拖动", "Fallback to native drag if still during initial window", "initialTimeoutMs"),
    def_choice!("gst-target-mode", "gesture", "algorithm", "几何识别引擎参数", "Recognition Engine", SettingLevel::Advanced, "gesture", "targetMode", "gesture.updateSettings", "\"underPointer\"", GESTURE_TARGET_CHOICES, "手势目标窗口判定模式", "Target Window Mode", "以光标下方窗口为准或以当前焦点窗口为准", "Target window under cursor or foreground", "targetMode"),
    def_int!("gst-min-seg", "gesture", "algorithm", "几何识别引擎参数", "Recognition Engine", SettingLevel::Advanced, "gesture", "minSegmentDistance", "gesture.updateSettings", "24", 12, 48, 4, "px", "最小有效识别距离", "Minimum Segment Distance", "移动低于此像素值不视为有效手势（防点击抖动误触）", "Minimum drag distance to register stroke", "minSegmentDistance"),
    def_int!("gst-threshold", "gesture", "algorithm", "几何识别引擎参数", "Recognition Engine", SettingLevel::Advanced, "gesture", "shapeMatchThreshold", "gesture.updateSettings", "75", 55, 100, 5, "%", "轨迹形状匹配严格度", "Shape Match Strictness", "数值越高要求划动越标准", "Gesture matching strictness", "shapeMatchThreshold"),
    def_toggle!("gst-replace-sim", "gesture", "algorithm", "几何识别引擎参数", "Recognition Engine", SettingLevel::Advanced, "gesture", "replaceSimilarTracks", "gesture.updateSettings", "true", "录制相似轨迹时自动覆盖旧规则", "Replace Similar Tracks", "新增手势若与现有轨迹高度重合时自动替换避免冲突", "Overwrite closely matching existing gesture tracks", "replaceSimilarTracks"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 6. 屏幕触发角与贴边 (hotcorner) — hotcorner.updateSettings
    //    说明：8 热区 × 6 交互模态 × 多屏覆写由 GPUI 专属可视化舞台直接读写
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("hc-enabled", "hotcorner", "", "触发角与贴边总控", "Hot Corners & Edges Control", SettingLevel::Essential, "hotcorner", "enabled", "hotcorner.updateSettings", "false", "启用屏幕触发角与贴边", "Enable Hot Corners & Edges", "将光标推至屏幕四角或四边，通过悬停、点击或滚轮毫秒级触发功能", "Trigger actions by hovering, clicking, or scrolling on screen corners and edges", "hotcorner edge enable chufajiao tiebian"),
    def_toggle!("hc-bypass-fs", "hotcorner", "", "触发角与贴边总控", "Hot Corners & Edges Control", SettingLevel::Standard, "hotcorner", "autoBypassFullscreen", "hotcorner.updateSettings", "true", "全屏应用自动避让", "Auto-Bypass Fullscreen", "玩全屏游戏或观影时自动静默屏幕四角与边缘热区", "Pause corners and edges in fullscreen apps", "hotcorner fullscreen")
        .with_dep("hc-enabled", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用屏幕触发角与贴边", "Enable Hot Corners & Edges first"),
    def_toggle!("hc-show-indicator", "hotcorner", "", "触发角与贴边总控", "Hot Corners & Edges Control", SettingLevel::Standard, "hotcorner", "showZoneIndicator", "hotcorner.updateSettings", "true", "触边微光承接提示条", "Edge Glow Indicator", "光标贴近已绑定的屏幕边缘或角落时浮现无焦点微光承接条，防止误点窗口边缘", "Show a non-focus glow bar when cursor touches an active screen corner or edge", "hotcorner edge indicator glow")
        .with_dep("hc-enabled", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用屏幕触发角与贴边", "Enable Hot Corners & Edges first"),
    def_toggle!("hc-ignore-shared", "hotcorner", "", "触发角与贴边总控", "Hot Corners & Edges Control", SettingLevel::Standard, "hotcorner", "ignoreSharedEdges", "hotcorner.updateSettings", "true", "多屏拼接内边自动静默", "Ignore Shared Multi-Monitor Edges", "双屏或多屏跨屏移动光标时，自动屏蔽相邻显示器接缝处的共享边与共享角", "Automatically mute shared inner edges and corners between adjacent monitors", "hotcorner multimonitor shared edge")
        .with_dep("hc-enabled", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用屏幕触发角与贴边", "Enable Hot Corners & Edges first"),
    def_int!("hc-delay", "hotcorner", "", "触发时机", "Trigger Timing", SettingLevel::Standard, "hotcorner", "delay", "hotcorner.updateSettings", "300", 100, 1000, 50, "ms", "悬停触发延迟", "Hover Dwell Delay", "仅作用于悬停触发，调大可减少滑过边缘误触（默认 300 ms）", "Dwell delay for hover triggers only (default 300 ms)", "hotcorner delay")
        .with_dep("hc-enabled", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用屏幕触发角与贴边", "Enable Hot Corners & Edges first"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 7. 快捷短语 (text_expander) — textExpander.updateSettings（总启停收归「功能模块」）
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("te-auto-excl", "text_expander", "", "短语引擎与隐私守卫", "Engine & Privacy Guard", SettingLevel::Essential, "text_expander", "autoExcludeSensitiveApps", "textExpander.updateSettings", "true", "自动避让密码管理器与安全终端", "Auto-Exclude Password Managers", "在 KeePass / 1Password / Bitwarden / 银行密码框内自动静默", "Automatically pause inside password managers", "autoExcludeSensitiveApps password 快捷短语 文本扩展器 text expander snippet"),
    def_toggle!("te-restore-clip", "text_expander", "", "短语引擎与隐私守卫", "Engine & Privacy Guard", SettingLevel::Standard, "text_expander", "restoreClipboard", "textExpander.updateSettings", "true", "展开长短语后静默恢复原剪贴板", "Restore Clipboard After Expand", "140ms 后自动还原用户原有剪贴板内容，零污染", "Silently restore previous clipboard", "restoreClipboard"),
    // 排除进程名单统一由下方「自定义排除应用」专属工作台承载（运行窗口拾取 + 屏幕准星抓窗 + 芯片一键移除），杜绝上下重复输入框

    // ═══════════════════════════════════════════════════════════════════════════
    // 8. 窗口管理 (window_manager) — 4 页签全量真实 RPC (windowManager.updateSettings)
    //    所有域路径严格带 "settings." 前缀，100% 对齐 WindowKitController::getSettingsJson
    //    与 WindowKitController::updateSettings 的 { "settings": { ... } } 嵌套结构
    // ═══════════════════════════════════════════════════════════════════════════
    // Tab 1: snap_zones
    def_toggle!("wm-snap-en", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Essential, "window_manager", "settings.features.snapZones", "windowManager.updateSettings", "false", "启用 SnapZones 磁吸分屏", "Enable SnapZones", "拖窗即可按自定义网格或画布分区丝滑吸附", "Snap windows into custom layouts on drag", "snapZones enable fenping"),
    def_choice!("wm-snap-trig", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Essential, "window_manager", "settings.snapZones.triggerMode", "windowManager.updateSettings", "\"shift\"", SNAP_TRIGGER_CHOICES, "拖窗激活磁吸方式", "Snap Trigger Mode", "按住 Shift、拖窗点右键或贴边自动激活分屏叠层", "How drag-to-snap overlay activates", "snap trigger shift")
        .with_dep("wm-snap-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 SnapZones 磁吸分屏", "Enable SnapZones first"),
    def_int!("wm-snap-edge", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Standard, "window_manager", "settings.snapZones.edgeThresholdPx", "windowManager.updateSettings", "20", 4, 64, 4, "px", "边缘自动唤醒阈值", "Edge Trigger Threshold", "采用边缘唤醒模式时距离屏幕边界的触发像素距离（4~64 px）", "Pixel margin from screen edge to trigger overlay", "edgeThresholdPx")
        .with_dep("wm-snap-trig", DepCondition::Equals("edge"), DepUnmetBehavior::Hide, "仅在边缘自动唤醒模式下生效", "Only active in Screen Edge trigger mode"),
    def_toggle!("wm-snap-span", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Standard, "window_manager", "settings.snapZones.spanMultipleZones", "windowManager.updateSettings", "true", "允许单窗口跨多个相邻分区合并吸附", "Span Multiple Zones", "拖到分区交界处即可同时占据多个格子", "Allow spanning adjacent zones", "spanMultipleZones")
        .with_dep("wm-snap-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 SnapZones 磁吸分屏", "Enable SnapZones first"),
    def_toggle!("wm-sz-wheel-layout", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Standard, "window_manager", "settings.snapZones.scrollWheelSwitchLayout", "windowManager.updateSettings", "true", "拖拽吸附时滚轮切换布局", "Scroll Wheel to Switch Layout While Dragging", "激活分屏浮层后滚动鼠标滚轮即时轮换当前显示器布局", "Scroll the mouse wheel while the snap overlay is active to cycle layouts on the current monitor", "scrollWheelSwitchLayout wheel layout switch")
        .with_dep("wm-snap-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 SnapZones 磁吸分屏", "Enable SnapZones first"),
    def_int!("wm-snap-gap", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Standard, "window_manager", "settings.snapZones.zoneGap", "windowManager.updateSettings", "16", 0, 48, 2, "px", "相邻分区窗口间距", "Zone Spacing Gap", "分屏窗口之间的美学呼吸留白", "Gap between snapped windows", "zoneGap")
        .with_dep("wm-snap-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 SnapZones 磁吸分屏", "Enable SnapZones first"),
    def_int!("wm-snap-opa", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Advanced, "window_manager", "settings.snapZones.overlayOpacity", "windowManager.updateSettings", "70", 15, 95, 5, "%", "分屏引导叠层透明度", "Overlay Opacity", "拖拽时半透明分区预览遮罩的不透明度", "Zone overlay opacity", "overlayOpacity")
        .with_dep("wm-snap-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 SnapZones 磁吸分屏", "Enable SnapZones first"),
    def_toggle!("wm-snap-num", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Standard, "window_manager", "settings.snapZones.showZoneNumbers", "windowManager.updateSettings", "true", "显示分区编号", "Show Zone Numbers", "在每个分屏格子中央醒目标注数字编号", "Display zone numbers on overlay", "showZoneNumbers")
        .with_dep("wm-snap-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 SnapZones 磁吸分屏", "Enable SnapZones first"),
    def_toggle!("wm-snap-allmon", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Advanced, "window_manager", "settings.snapZones.showOnAllMonitors", "windowManager.updateSettings", "false", "拖窗时在所有显示器同步显示分屏叠层", "Show Overlay on All Monitors", "多屏拖拽窗口时所有屏幕同时亮起分屏热区", "Render snap overlays across all connected monitors", "showOnAllMonitors")
        .with_dep("wm-snap-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 SnapZones 磁吸分屏", "Enable SnapZones first"),
    def_toggle!("wm-snap-rem", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Advanced, "window_manager", "settings.snapZones.rememberLastZone", "windowManager.updateSettings", "true", "新打开同应用自动归位上次分区", "Remember Last Zone", "自动将重启的应用贴靠回之前的分屏格子", "Move reopened apps to last known zone", "rememberLastZone")
        .with_dep("wm-snap-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 SnapZones 磁吸分屏", "Enable SnapZones first"),
    def_toggle!("wm-snap-rest", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Advanced, "window_manager", "settings.snapZones.restoreOriginalSize", "windowManager.updateSettings", "true", "拖离分区自动恢复原始窗口尺寸", "Restore Original Size on Unsnap", "把窗口从分屏格子拉出时还原原本宽高", "Restore pre-snap dimensions when dragging away", "restoreOriginalSize")
        .with_dep("wm-snap-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 SnapZones 磁吸分屏", "Enable SnapZones first"),
    def_toggle!("wm-snap-vd", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Advanced, "window_manager", "settings.snapZones.perVirtualDesktop", "windowManager.updateSettings", "false", "按虚拟桌面独立绑定不同分屏布局", "Per-Virtual-Desktop Layouts", "让办公桌面与编码桌面拥有各自专属的分屏结构", "Assign distinct layouts per virtual desktop", "perVirtualDesktop")
        .with_dep("wm-snap-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 SnapZones 磁吸分屏", "Enable SnapZones first"),

    // Tab 2: workspaces
    def_toggle!("wm-ws-en", "window_manager", "workspaces", "工作区快照配置", "Workspaces Settings", SettingLevel::Essential, "window_manager", "settings.features.workspaces", "windowManager.updateSettings", "false", "启用 Workspaces 一键工作区", "Enable Workspaces", "一键启动整组项目应用并自动摆放到指定屏幕与分屏位", "Launch and arrange app groups in one click", "workspaces enable gongzuoqu"),
    def_hotkey!("wm-hk-ws-hub", "window_manager", "workspaces", "工作区快照配置", "Workspaces Settings", SettingLevel::Essential, "WindowKit: Open Workspace Hub", "呼出工作区快捷中枢快捷键", "Workspace Hub Shortcut", "随时一键切换不同工作场景快照", "Open quick Workspace Hub launcher", "workspace hub hotkey")
        .with_dep("wm-ws-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Workspaces 一键工作区", "Enable Workspaces first"),
    def_choice!("wm-ws-unrel", "window_manager", "workspaces", "工作区快照配置", "Workspaces Settings", SettingLevel::Standard, "window_manager", "settings.workspaces.unrelatedAction", "windowManager.updateSettings", "\"keep\"", WS_UNRELATED_CHOICES, "启动工作区时对无关窗口的处理", "Unrelated Windows Policy", "选择保留原状、最小化到任务栏或收纳到系统托盘", "How to handle apps not in the launched workspace", "unrelatedAction workspaces policy")
        .with_dep("wm-ws-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Workspaces 一键工作区", "Enable Workspaces first"),

    // Tab 3: quick_switch
    def_toggle!("wm-qs-en", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Essential, "window_manager", "settings.features.quickSwitch", "windowManager.updateSettings", "false", "启用 Quick Switch 窗口速切", "Enable Quick Switch", "支持拼音搜窗、数字 1-9 直达与 60FPS DWM 实景预览", "Pinyin window filter, 1-9 jump & live DWM preview", "quickSwitch alttab"),
    def_toggle!("wm-qs-alttab", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Essential, "window_manager", "settings.quickSwitch.replaceAltTab", "windowManager.updateSettings", "true", "接管系统 Alt+Tab 切窗体验", "Replace System Alt+Tab", "用更清晰高效的纯原生切窗面板取代默认 Alt+Tab", "Use Quick Switch for Alt+Tab", "replaceAltTab")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),
    def_toggle!("wm-qs-same", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Standard, "window_manager", "settings.quickSwitch.sameAppEnabled", "windowManager.updateSettings", "false", "启用同应用窗口速切 (Alt+`)", "Same-App Switch (Alt+`)", "像 macOS Command+` 一样仅在当前软件多窗口间切换", "Cycle windows of current app only", "sameAppEnabled")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),
    def_toggle!("wm-qs-prev", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Standard, "window_manager", "settings.quickSwitch.showPreview", "windowManager.updateSettings", "true", "显示右侧 60FPS DWM 实时窗口预览", "Show Live DWM Preview", "悬停或键盘选中即刻呈现真实动态画面", "Live thumbnail preview of hovered window", "showPreview")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),
    def_toggle!("wm-qs-prev-desk", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Standard, "window_manager", "settings.quickSwitch.previewInDesktopPosition", "windowManager.updateSettings", "false", "预览画布按真实桌面屏幕位置排版", "Preview in Desktop Position", "按目标窗口在屏幕上的真实相对位置呈现缩略布局", "Render preview thumbnail in its real desktop layout position", "previewInDesktopPosition")
        .with_dep("wm-qs-prev", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启右侧实时窗口预览", "Enable Live DWM Preview first"),
    def_toggle!("wm-qs-curmon", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Advanced, "window_manager", "settings.quickSwitch.currentMonitorOnly", "windowManager.updateSettings", "false", "仅列出当前显示器窗口", "Current Monitor Only", "多屏办公时只筛选鼠标所在屏幕上的窗口", "List windows on active monitor only", "currentMonitorOnly")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),
    def_toggle!("wm-qs-curd", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Advanced, "window_manager", "settings.quickSwitch.currentDesktopOnly", "windowManager.updateSettings", "true", "仅列出当前虚拟桌面窗口", "Current Virtual Desktop Only", "屏蔽其他虚拟桌面的窗口干扰", "Show windows on current desktop only", "currentDesktopOnly")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),
    def_toggle!("wm-qs-nums", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Standard, "window_manager", "settings.quickSwitch.showNumbers", "windowManager.updateSettings", "true", "显示 1-9 快捷直达角标", "Show 1-9 Jump Numbers", "按数字键 1-9 一键直达对应窗口", "Show numeric shortcuts on rows", "showNumbers")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),
    def_toggle!("wm-qs-appnames", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Advanced, "window_manager", "settings.quickSwitch.showAppNames", "windowManager.updateSettings", "false", "标题右侧附加所属进程名称", "Show App Process Names", "同时展示窗口标题与可执行程序名称便于区分", "Append process name beside window title", "showAppNames")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),
    def_toggle!("wm-qs-lgicons", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Advanced, "window_manager", "settings.quickSwitch.largeIcons", "windowManager.updateSettings", "true", "列表项显示大号高清应用图标", "Large Application Icons", "高分屏下更直观识别应用图标", "Use large crisp app icons in list", "largeIcons")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),
    def_toggle!("wm-qs-borders", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Advanced, "window_manager", "settings.quickSwitch.visibleBorders", "windowManager.updateSettings", "true", "为预览卡片绘制微晶描边", "Visible Card Borders", "勾勒窗口预览卡与列表项的清晰边界", "Draw hairline borders around preview cards", "visibleBorders")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),
    def_choice!("wm-qs-dens", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Advanced, "window_manager", "settings.quickSwitch.density", "windowManager.updateSettings", "\"comfortable\"", QS_DENSITY_CHOICES, "切窗列表行高密度", "Switcher Row Density", "紧凑或舒展列表布局", "List row density", "density")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),
    def_toggle!("wm-qs-pinyin", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Standard, "window_manager", "settings.quickSwitch.enablePinyinSearch", "windowManager.updateSettings", "true", "开启中文拼音与首字母搜窗", "Enable Pinyin Window Search", "切窗面板内直接打拼音首字母秒定位窗口", "Filter open windows via Pinyin", "enablePinyinSearch")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),
    def_toggle!("wm-qs-rembounds", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Advanced, "window_manager", "settings.quickSwitch.rememberBounds", "windowManager.updateSettings", "true", "记住切窗面板拖拽尺寸与比例", "Remember Panel Bounds", "保留手动调整后的切窗面板宽高与预览分栏比例", "Persist resized Quick Switch window dimensions", "rememberBounds")
        .with_dep("wm-qs-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用 Quick Switch 窗口速切", "Enable Quick Switch first"),

    // Tab 4: utilities
    def_toggle!("wm-aot-en", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Essential, "window_manager", "settings.features.alwaysOnTop", "windowManager.updateSettings", "false", "启用窗口置顶 (Always on Top)", "Enable Always on Top", "一键将任意窗口钉在最前方并绘制醒目边框", "Pin any window above others", "alwaysOnTop zhiding"),
    def_toggle!("wm-aot-brd", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Standard, "window_manager", "settings.alwaysOnTop.showBorder", "windowManager.updateSettings", "true", "置顶窗口显示彩色识别边框", "Show Pinned Border", "清晰区分当前哪些窗口处于置顶态", "Draw colored border around pinned window", "alwaysOnTop border")
        .with_dep("wm-aot-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用窗口置顶", "Enable Always on Top first"),
    def_int!("wm-aot-thick", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Standard, "window_manager", "settings.alwaysOnTop.borderThickness", "windowManager.updateSettings", "2", 1, 12, 1, "px", "置顶边框线宽", "Pinned Border Thickness", "调整置顶窗口高亮描边的粗细（1~12 px）", "Border thickness for pinned windows", "alwaysOnTop borderThickness")
        .with_dep("wm-aot-brd", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启彩色识别边框", "Enable colored indicator border first"),
    def_color!("wm-aot-col", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Standard, "window_manager", "settings.alwaysOnTop.borderColor", "windowManager.updateSettings", "\"#0ea5e9\"", "置顶边框颜色", "Pinned Border Color", "自定义置顶窗口边框颜色", "Color of always-on-top frame", "alwaysOnTop color")
        .with_dep("wm-aot-brd", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启彩色识别边框", "Enable colored indicator border first"),
    def_toggle!("wm-opa-en", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Standard, "window_manager", "settings.features.opacity", "windowManager.updateSettings", "false", "启用窗口透明度调节", "Enable Window Opacity", "支持热键或标题栏滚轮微调半透明对比参考", "Adjust window transparency", "opacity touming"),
    def_toggle!("wm-opa-whl", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Standard, "window_manager", "settings.opacity.wheelOnTitlebar", "windowManager.updateSettings", "true", "标题栏滚轮直接调节透明度", "Titlebar Scroll Opacity", "光标悬停窗口标题栏滚动滚轮即时调透", "Scroll on titlebar to change opacity", "wheelOnTitlebar")
        .with_dep("wm-opa-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用窗口透明度调节", "Enable Window Opacity first"),
    def_int!("wm-opa-step", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Standard, "window_manager", "settings.opacity.stepPercent", "windowManager.updateSettings", "10", 5, 25, 5, "%", "单步透明度调节幅度", "Opacity Step Percent", "每次按热键或滚动标题栏变化的百分比步长（5~25%）", "Step increment when adjusting window opacity", "opacity stepPercent")
        .with_dep("wm-opa-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用窗口透明度调节", "Enable Window Opacity first"),
    def_int!("wm-opa-min", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Standard, "window_manager", "settings.opacity.minPercent", "windowManager.updateSettings", "25", 10, 80, 5, "%", "最低透明度安全下限", "Minimum Opacity Floor", "防止窗口调成完全透明后难以找回（10~80%）", "Lowest opacity allowed to keep windows visible", "opacity minPercent")
        .with_dep("wm-opa-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用窗口透明度调节", "Enable Window Opacity first"),
    def_toggle!("wm-altdrag-en", "window_manager", "utilities", "任意拖拽与焦点高亮", "Alt-Drag & Focus Border", SettingLevel::Standard, "window_manager", "settings.features.altDrag", "windowManager.updateSettings", "false", "启用 Alt+任意位置拖移与缩放窗口", "Enable Alt-Drag Move/Resize", "按住修饰键在窗口任意位置左键拖拽移动、右键拖拽缩放", "Move/resize windows from anywhere", "altDrag"),
    def_choice!("wm-altdrag-mod", "window_manager", "utilities", "任意拖拽与焦点高亮", "Alt-Drag & Focus Border", SettingLevel::Standard, "window_manager", "settings.altDrag.modifier", "windowManager.updateSettings", "\"alt\"", ALTDRAG_MOD_CHOICES, "任意拖拽触发修饰键", "Alt-Drag Modifier", "若与设计软件 Alt 冲突可切换为 Ctrl+Alt", "Modifier key for Alt-Drag", "altDrag modifier")
        .with_dep("wm-altdrag-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用任意拖拽", "Enable Alt+Drag Window first"),
    def_toggle!("wm-altdrag-snap", "window_manager", "utilities", "任意拖拽与焦点高亮", "Alt-Drag & Focus Border", SettingLevel::Standard, "window_manager", "settings.altDrag.snapToZones", "windowManager.updateSettings", "true", "Alt 任意拖拽联动 SnapZones 磁吸", "Alt-Drag Snaps to Zones", "使用 Alt 拖移窗口时无缝衔接分屏热区吸附", "Snap windows to zones during Alt-Drag", "altDrag snapToZones")
        .with_dep("wm-altdrag-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用任意拖拽", "Enable Alt+Drag Window first"),
    def_toggle!("wm-altdrag-edges", "window_manager", "utilities", "任意拖拽与焦点高亮", "Alt-Drag & Focus Border", SettingLevel::Standard, "window_manager", "settings.altDrag.snapToEdges", "windowManager.updateSettings", "true", "Alt 拖移与缩放吸附屏幕与相邻窗口边缘", "Snap to Screen & Window Edges", "按住 Alt 移动或右键缩放时，自动吸附工作区四边与其他可见窗口可视边缘", "Automatically snap to monitor work-area edges and adjacent visible window edges when Alt-dragging or resizing", "altDrag snapToEdges magnetic edge xifu bianyuan")
        .with_dep("wm-altdrag-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用任意拖拽", "Enable Alt+Drag Window first"),
    def_toggle!("wm-focus-en", "window_manager", "utilities", "任意拖拽与焦点高亮", "Alt-Drag & Focus Border", SettingLevel::Standard, "window_manager", "settings.features.focusBorder", "windowManager.updateSettings", "false", "启用当前活动窗口焦点高亮边框", "Enable Active Focus Border", "多屏办公时一眼锁定键盘焦点所在窗口", "Highlight active window border", "focusBorder"),
    def_int!("wm-focus-thick", "window_manager", "utilities", "任意拖拽与焦点高亮", "Alt-Drag & Focus Border", SettingLevel::Standard, "window_manager", "settings.focusBorder.thickness", "windowManager.updateSettings", "2", 1, 10, 1, "px", "焦点边框线宽", "Focus Border Thickness", "调整当前活动窗口高亮边框的像素粗细（1~10 px）", "Active focus border width", "focusBorder thickness")
        .with_dep("wm-focus-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用焦点高亮边框", "Enable Focus Highlight Border first"),
    def_color!("wm-focus-col", "window_manager", "utilities", "任意拖拽与焦点高亮", "Alt-Drag & Focus Border", SettingLevel::Standard, "window_manager", "settings.focusBorder.color", "windowManager.updateSettings", "\"#8b5cf6\"", "焦点高亮边框颜色", "Focus Border Color", "自定义活动窗口高亮外框颜色", "Color of active focus border", "focusBorder color")
        .with_dep("wm-focus-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用焦点高亮边框", "Enable Focus Highlight Border first"),
    def_int!("wm-focus-rad", "window_manager", "utilities", "任意拖拽与焦点高亮", "Alt-Drag & Focus Border", SettingLevel::Advanced, "window_manager", "settings.focusBorder.cornerRadius", "windowManager.updateSettings", "10", 0, 24, 2, "px", "焦点边框圆角半径", "Focus Border Corner Radius", "匹配 Windows 11 圆角或经典直角窗口外观", "Corner radius of focus border", "focusBorder cornerRadius")
        .with_dep("wm-focus-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用焦点高亮边框", "Enable Focus Highlight Border first"),
    def_toggle!("wm-mm-en", "window_manager", "utilities", "多屏协同与托盘收纳", "Multi-Monitor & Tray Minimize", SettingLevel::Standard, "window_manager", "settings.features.multiMonitor", "windowManager.updateSettings", "false", "启用多屏协同与托盘收纳模块", "Enable Multi-Monitor & Tray Tools", "统一开启新窗居屏、跨屏救援与任意窗口收纳到托盘", "Enable multi-monitor placement and tray minimize tools", "multiMonitor enable"),
    def_toggle!("wm-mm-center", "window_manager", "utilities", "多屏协同与托盘收纳", "Multi-Monitor & Tray Minimize", SettingLevel::Standard, "window_manager", "settings.multiMonitor.centerNewWindows", "windowManager.updateSettings", "false", "新打开窗口自动居中于鼠标所在屏幕", "Center New Windows on Cursor Monitor", "彻底告别多屏时弹窗跑偏到副屏角落", "Place newly opened windows on active monitor", "centerNewWindows")
        .with_dep("wm-mm-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用多屏协同模块", "Enable Multi-Monitor Tools first"),
    def_toggle!("wm-mm-tray", "window_manager", "utilities", "多屏协同与托盘收纳", "Multi-Monitor & Tray Minimize", SettingLevel::Standard, "window_manager", "settings.multiMonitor.enableTrayMinimize", "windowManager.updateSettings", "true", "允许将任意窗口收纳至系统托盘", "Enable Minimize to Tray", "给任务栏减负，一键收纳不常用但需保活的窗口", "Minimize any window to system tray", "enableTrayMinimize")
        .with_dep("wm-mm-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用多屏协同模块", "Enable Multi-Monitor Tools first"),
    def_action!("wm-act-rescue", "window_manager", "utilities", "多屏协同与托盘收纳", "Multi-Monitor & Tray Minimize", SettingLevel::Standard, "救援屏外失踪窗口", "还原全部托盘窗口", false, "一键窗口急救工具", "Window Rescue Tools", "拔掉外接显示器后快速拉回卡在屏外的窗口，或还原全部托盘窗口", "Recover off-screen or tray-minimized windows", "rescue restore tray"),

    // 9. 键鼠映射 (keyboard_remapper) — 2 页签 (rules / filters)，全工作台直出，总启停收归「功能模块」
    // 10. 全局搜索 (search) — 4 页签真实 RPC (search.saveSettings)
    def_hotkey!("srch-hk-main", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Essential, "Toggle Search", "全局搜索呼出快捷键", "Instant Search Shortcut", "毫秒级搜索全盘文件、应用、书签与文档内容（支持绑定 Win+S）", "Open Instant Search anywhere (supports Win+S)", "search hotkey alt+space win+s sousuo 全局搜索 文件搜索 全局快速搜索 file search"),
    def_toggle!("srch-takeover-wins", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "takeoverWinS", "search.saveSettings", "false", "接管系统 Win+S 快捷键", "Take Over System Win+S Shortcut", "开启后按 Win+S 直接呼出 Tools3000 搜索，关闭立即还原", "Open Tools3000 Search on Win+S; restores Windows Search when off", "takeoverWinS win+s windows search"),
    def_hotkey!("srch-hk-folder", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "Search In Current Folder", "限定当前目录极速搜索快捷键", "Search In Current Folder Shortcut", "在资源管理器中一键只搜当前文件夹内部文件", "Search strictly within active Explorer folder", "folder search hotkey"),
    def_text!("srch-preview-sc", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "previewShortcut", "search.saveSettings", "\"Alt+P\"", "搜索结果快速预览快捷键", "Quick Preview Shortcut", "在搜索窗口内快速打开/关闭 QuickLook 预览面板（默认 Alt+P）", "Shortcut inside Search to toggle QuickLook preview", "previewShortcut quicklook"),
    def_toggle!("srch-hide-blur", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Essential, "search", "hideOnBlur", "search.saveSettings", "false", "点击窗外失焦时自动隐藏", "Auto-Hide on Focus Loss", "点击搜索窗口外部区域时立即自动收起", "Hide search window when clicking outside", "search hideOnBlur"),
    def_toggle!("srch-hide-open", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Essential, "search", "hideOnOpen", "search.saveSettings", "false", "回车打开目标文件后自动隐藏", "Hide After Opening Item", "启动程序或打开文档后自动收起搜索框", "Dismiss search after launching result", "search hideOnOpen"),
    def_toggle!("srch-clear-show", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "clearQueryOnShow", "search.saveSettings", "false", "每次呼出清空上次输入关键词", "Clear Query on Open", "关闭则自动全选上次关键词方便接着查或直接覆盖", "Reset search text each time opened", "clearQueryOnShow"),
    def_toggle!("srch-bypass-fs", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "autoBypassFullscreen", "search.saveSettings", "true", "全屏应用自动避让搜索热键", "Auto-Bypass Fullscreen", "全屏游戏或观影中自动静默搜索热键防止误切桌面", "Avoid opening Search over fullscreen apps", "autoBypassFullscreen"),
    def_toggle!("srch-auto-scope", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "autoScopeActiveFolder", "search.saveSettings", "false", "在资源管理器内自动限定当前文件夹", "Auto-Scope Active Explorer Folder", "从资源管理器呼出全局搜索时自动附带当前目录范围过滤", "Scope search to active Explorer directory automatically", "autoScopeActiveFolder"),
    SettingDef {
        id: "srch-ctx-folder",
        page_id: "search",
        tab_id: "general",
        section_zh: "呼出热键与窗口行为",
        section_en: "Hotkeys & Window Behavior",
        level: SettingLevel::Standard,
        kind: ControlKind::Toggle,
        domain: "search",
        field_path: "contextMenuFolderSearch",
        rpc_method: "search.saveSettings",
        default_json: "false",
        label_key: "search.contextMenuFolderSearchTitle",
        desc_key: "search.contextMenuFolderSearchDesc",
        fallback_zh: "资源管理器文件夹右键「使用 Tools3000 搜索」",
        fallback_en: "Explorer Folder Right-Click \"Search with Tools3000\"",
        desc_fallback_zh: "在文件夹、目录空白处与磁盘驱动器右键菜单中添加目录搜索入口（默认关闭，纯当前用户注册，同类型启用多项时自动收进 Tools3000 子菜单）",
        desc_fallback_en: "Add folder-scoped search to Explorer folder, background, and drive right-click menus (off by default, per-user HKCU, auto-groups into a Tools3000 submenu when multiple items are enabled)",
        keywords: "contextMenuFolderSearch context menu explorer folder background drive right click search youjian caidan wenjianjia mulu sousuo 右键菜单 文件夹 目录 搜索",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: &[],
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },
    def_toggle!("srch-explorer-type", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "explorerTypeToSearch", "search.saveSettings", "false", "在资源管理器文件区直接打字搜索当前目录", "Type Directly in Explorer to Search Folder", "开启后在文件夹空白区直接打字即可呼出当前目录搜索", "Type directly in Explorer file list to search the active folder", "explorerTypeToSearch direct type explorer folder"),

    def_toggle!("srch-pinyin", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Essential, "search", "pinyinEnabled", "search.saveSettings", "true", "启用中文全拼与首字母检索", "Pinyin & Initials Matching", "输入 jh 或 jihua 毫秒匹配中文文件名", "Match Chinese filenames by Pinyin", "pinyinEnabled"),
    def_toggle!("srch-live-ref", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "liveRefreshEnabled", "search.saveSettings", "true", "文件变动实时刷新结果", "Live Result Refresh", "搜索窗口打开期间文件新建或重命名时自动实时刷新", "Refresh open search results live on filesystem changes", "liveRefreshEnabled usn"),
    def_choice!("srch-def-mode", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "defaultSearchMode", "search.saveSettings", "\"name\"", SEARCH_MODE_CHOICES, "呼出默认检索模式", "Default Search Mode", "仅匹配文件名、文件名+正文双搜或仅搜正文内容", "Default filename vs content search mode", "defaultSearchMode name both content"),
    def_choice!("srch-ranking", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "rankingProfile", "search.saveSettings", "\"balanced_frecency\"", SEARCH_RANKING_CHOICES, "智能排序权重档案", "Result Ranking Profile", "选择启动器优先、文件优先或书签与开发排序预设", "Choose Launcher First, Files First, or Bookmarks & Dev preset", "rankingProfile frecency"),
    def_toggle!("srch-path", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Advanced, "search", "matchPath", "search.saveSettings", "false", "默认同时匹配完整父目录路径", "Match Full Path", "关闭则优先精准匹配文件名，结果更干净", "Match directory path in addition to filename", "matchPath"),
    def_toggle!("srch-case", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Advanced, "search", "caseSensitive", "search.saveSettings", "false", "默认区分大小写", "Case Sensitive", "开启后严格区分英文大小写", "Case-sensitive filename matching", "caseSensitive"),
    def_choice!("srch-def-cat", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "defaultCategory", "search.saveSettings", "\"all\"", SEARCH_CAT_CHOICES, "呼出默认搜索分类", "Default Category", "打开搜索窗时默认选中的标签页", "Default tab on open", "defaultCategory defaultPinnedSearchId 呼出默认范围 常用搜索 pinned default scope")
        .with_dep("srch-def-mode", DepCondition::NotEquals("content"), DepUnmetBehavior::Hide, "仅搜正文内容模式不区分默认分类", "Content-only search mode ignores default category"),
    def_choice!("srch-icon", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Advanced, "search", "iconStyle", "search.saveSettings", "\"native\"", SEARCH_ICON_CHOICES, "结果列表图标风格", "Result Icon Style", "使用原生 Shell 缩略图标或极致轻量矢量图标", "Native Shell or vector icons", "iconStyle"),
    def_int!("srch-max", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "maxResults", "search.saveSettings", "0", 0, 10000, 50, "", "单次展示结果上限（0 为不限）", "Max Results (0=All)", "设为 0 展示全部结果（最高支持 10,000 条）", "Max results per query (0 = unlimited, up to 10,000)", "maxResults"),

    // 内存治理归位 Tab 2 `service`（与索引服务状态监控强聚合，消除跨 Tab 认知割裂）
    def_choice!("srch-mem-mode", "search", "service", "索引服务内存治理", "Index Service Memory Governance", SettingLevel::Standard, "search", "memoryMode", "search.saveSettings", "\"idle_trim\"", SEARCH_MEM_CHOICES, "索引服务内存驻留策略", "Index Service Memory Mode", "选择全量常驻、闲置自动收缩工作集或闲置自动停服", "Service RAM retention profile", "memoryMode full_resident idle_trim idle_stop"),
    def_toggle!("srch-keep-win", "search", "service", "索引服务内存治理", "Index Service Memory Governance", SettingLevel::Advanced, "search", "keepWindowResident", "search.saveSettings", "false", "搜索窗口隐藏后保持常驻内存", "Keep Search Window Resident", "牺牲少量常驻内存换取二次呼出 0ms 渲染唤醒", "Keep search UI window alive when hidden", "keepWindowResident"),
    def_int!("srch-trim-min", "search", "service", "索引服务内存治理", "Index Service Memory Governance", SettingLevel::Standard, "search", "idleTrimMinutes", "search.saveSettings", "2", 1, 240, 5, "min", "闲置自动收缩工作集时长", "Idle Trim Minutes", "超过设定分钟无查询后自动向系统归还闲置物理内存（1~240 分钟）", "Trim service RAM after idle minutes", "idleTrimMinutes")
        .with_dep("srch-mem-mode", DepCondition::Equals("idle_trim"), DepUnmetBehavior::Hide, "仅在「闲置自动收缩」模式下生效", "Only active in 'Idle Auto-Trim' mode"),
    def_int!("srch-stop-min", "search", "service", "索引服务内存治理", "Index Service Memory Governance", SettingLevel::Standard, "search", "idleStopMinutes", "search.saveSettings", "30", 1, 1440, 1, "min", "闲置自动停止服务时长", "Idle Stop Minutes", "闲置停服模式下超过设定分钟自动释放全部索引服务内存（1~1440 分钟）", "Stop index service after idle minutes in idle_stop mode (1-1440 min)", "idleStopMinutes")
        .with_dep("srch-mem-mode", DepCondition::Equals("idle_stop"), DepUnmetBehavior::Hide, "仅在「闲置自动停服」模式下生效", "Only active in 'Idle Auto-Stop' mode"),
    def_toggle!("srch-stop-on-exit", "search", "service", "索引服务内存治理", "Index Service Memory Governance", SettingLevel::Standard, "search", "stopServiceOnExit", "search.saveSettings", "false", "退出 Tools3000 时一并停止搜索服务", "Stop Search Service on App Exit", "默认关闭以保持秒搜热态；开启后彻底退出软件时自动停止后台索引服务，释放全部常驻内存（下次呼出需短暂冷启）", "Off by default for instant relaunch; when enabled, stops the background index service upon exiting Tools3000 (next search requires a brief cold start)", "stopServiceOnExit exit stop service memory"),
    def_toggle!("srch-ext-api", "search", "integration", "外部 CLI 与 AI MCP 管道", "External CLI & MCP Pipe", SettingLevel::Standard, "search", "externalApiEnabled", "search.saveSettings", "false", "开启外部 CLI 与 MCP AI 工具本地管道", "Enable External CLI / MCP Pipe", "允许 tools3000-cli 与 AI 编程助手毫秒查询本机文件索引", "Expose local secure named pipe for CLI & MCP", "externalApiEnabled cli mcp"),
    def_toggle!("srch-ev-compat", "search", "integration", "外部 CLI 与 AI MCP 管道", "External CLI & MCP Pipe", SettingLevel::Advanced, "search", "everythingIpcCompat", "search.saveSettings", "false", "兼容 Everything 1.4 IPC 查询桥", "Everything 1.4 IPC Bridge", "允许依赖 Everything IPC 的第三方工具透明接入 Tools3000 索引", "Respond to legacy Everything 1.4 IPC clients", "everythingIpcCompat"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 11. 对话框助手 (dialog_enhancer) — 2 页签 (behavior / lists)，总启停收归「功能模块」
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("dlg-per-app", "dialog_enhancer", "behavior", "文件对话框核心增强", "File Dialog Acceleration", SettingLevel::Essential, "dialog", "perAppMemory", "dialog.updateConfig", "true", "分应用自动记忆上次打开/保存目录", "Per-App Path Memory", "不同软件各自记住上次访问的工作目录", "Remember last folder per application", "perAppMemory"),
    def_toggle!("dlg-qswitch", "dialog_enhancer", "behavior", "文件对话框核心增强", "File Dialog Acceleration", SettingLevel::Essential, "dialog", "quickSwitch", "dialog.updateConfig", "true", "对话框中键弹出快捷跳转菜单", "Middle-Click Quick Jump", "在文件框空白处按中键或热键直达收藏夹与打开中的资源管理器目录", "Middle-click inside file dialog to jump fast", "quickSwitch middle click"),
    def_text!("dlg-hk-jump", "dialog_enhancer", "behavior", "文件对话框核心增强", "File Dialog Acceleration", SettingLevel::Standard, "dialog", "quickJumpHotkey", "dialog.updateConfig", "\"Ctrl+G\"", "对话框快捷跳转菜单热键", "Quick Jump Hotkey", "仅在文件对话框前台时生效（默认 Ctrl+G），清空即禁用", "Scoped shortcut inside file dialogs (default Ctrl+G)", "quickJumpHotkey ctrl+g")
        .with_dep("dlg-qswitch", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启对话框快捷跳转菜单", "Enable Dialog Quick Jump first"),
    def_toggle!("dlg-autosw", "dialog_enhancer", "behavior", "文件对话框核心增强", "File Dialog Acceleration", SettingLevel::Standard, "dialog", "autoSwitch", "dialog.updateConfig", "true", "自动跟随当前激活的资源管理器路径", "Auto-Follow Active Explorer", "文件对话框弹出瞬间自动跳转至最近激活的文件夹", "Auto-navigate dialog to active Explorer folder", "autoSwitch follow explorer"),
    def_toggle!("dlg-ribbon", "dialog_enhancer", "behavior", "文件对话框核心增强", "File Dialog Acceleration", SettingLevel::Essential, "dialog", "ribbonEnabled", "dialog.updateConfig", "true", "在对话框边缘挂载快捷收藏导航条 (Ribbon)", "Show Quick Ribbon Bar", "贴边展示常用目录与打开中的文件夹一键直达", "Attach quick-jump ribbon bar to dialogs", "ribbonEnabled"),
    def_choice!("dlg-rib-pos", "dialog_enhancer", "behavior", "文件对话框核心增强", "File Dialog Acceleration", SettingLevel::Standard, "dialog", "ribbonPosition", "dialog.updateConfig", "\"top-right\"", DIALOG_RIBBON_POS_CHOICES, "导航条停靠位置", "Ribbon Dock Position", "贴在对话框顶部靠右/居中或底部靠右/居中外缘", "Dock ribbon at top/bottom right or center", "ribbonPosition")
        .with_dep("dlg-ribbon", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用快捷收藏导航条", "Enable Favorites Ribbon first"),
    def_toggle!("dlg-inline", "dialog_enhancer", "behavior", "内嵌即打即搜与系统集成", "Inline Search & System Recent", SettingLevel::Standard, "dialog", "inlineSearchEnabled", "dialog.updateConfig", "true", "对话框内嵌极速路径搜索浮窗", "Inline Path Search", "直接在文件框里打字搜全盘目录毫秒跳转", "Search folders inline inside dialogs", "inlineSearchEnabled"),
    def_text!("dlg-hk-inline", "dialog_enhancer", "behavior", "内嵌即打即搜与系统集成", "Inline Search & System Recent", SettingLevel::Standard, "dialog", "inlineSearchHotkey", "dialog.updateConfig", "\"Ctrl+Shift+G\"", "内嵌路径搜索热键", "Inline Search Hotkey", "仅在文件对话框前台生效（默认 Ctrl+Shift+G），清空即禁用", "Scoped inline search shortcut inside dialogs", "inlineSearchHotkey ctrl+shift+g")
        .with_dep("dlg-inline", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用对话框内嵌路径搜索", "Enable Inline Path Search first"),
    def_toggle!("dlg-type-dlg", "dialog_enhancer", "behavior", "内嵌即打即搜与系统集成", "Inline Search & System Recent", SettingLevel::Advanced, "dialog", "directTypeInDialog", "dialog.updateConfig", "false", "打开/保存窗口中直接打字搜索", "Type to Search in File Dialogs", "选中文件列表时直接敲字母即可快速搜文件并跳转（不影响文件名输入框与重命名）", "Start typing in a file dialog's file list to search and jump directly (does not affect filename inputs or renaming)", "directTypeInDialog"),
    def_toggle!("dlg-sys-rec", "dialog_enhancer", "behavior", "内嵌即打即搜与系统集成", "Inline Search & System Recent", SettingLevel::Standard, "dialog", "includeSystemRecent", "dialog.updateConfig", "true", "「最近」菜单融合 Windows 系统最近位置", "Merge Windows Recent Locations", "合并系统历史打开过的文件夹记录", "Include Windows Recent folders", "includeSystemRecent"),
    SettingDef {
        id: "dlg-ctx-fav",
        page_id: "dialog_enhancer",
        tab_id: "behavior",
        section_zh: "内嵌即打即搜与系统集成",
        section_en: "Inline Search & System Recent",
        level: SettingLevel::Standard,
        kind: ControlKind::Toggle,
        domain: "dialog",
        field_path: "contextMenuAddFavorite",
        rpc_method: "dialog.updateConfig",
        default_json: "false",
        label_key: "dialog.contextMenuAddFavoriteTitle",
        desc_key: "dialog.contextMenuAddFavoriteDesc",
        fallback_zh: "资源管理器文件夹右键「添加到对话框常用收藏」",
        fallback_en: "Explorer Folder Right-Click \"Add to Dialog Favorites\"",
        desc_fallback_zh: "在文件夹或目录空白处右键即可一键收藏进对话框助手工作区（默认关闭，同类型启用多项时自动收进 Tools3000 子菜单）",
        desc_fallback_en: "Bookmark folders into Dialog Enhancer favorites from Explorer right-click menu (off by default)",
        keywords: "contextMenuAddFavorite context menu explorer folder right click dialog favorite bookmark youjian caidan wenjianjia shoucang duihuakuang 右键菜单 文件夹 对话框 收藏",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: &[],
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },

    // ═══════════════════════════════════════════════════════════════════════════
    // 12. 文件占用解锁 (file_locksmith) — system.updateShellMenuConfig
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("fl-ctx-en", "file_locksmith", "", "资源管理器右键集成", "Explorer Context Menu", SettingLevel::Essential, "file_locksmith", "enabled", "system.updateShellMenuConfig", "false", "在系统右键菜单添加「用 Tools3000 解锁占用」", "Add Explorer Context Menu", "右键任意无法删除/重命名的文件或文件夹一键查杀占用进程", "Add Unlock with Tools3000 to right-click menu", "fileLocksmith context menu jiesuo"),
    def_toggle!("fl-shift", "file_locksmith", "", "资源管理器右键集成", "Explorer Context Menu", SettingLevel::Standard, "file_locksmith", "shiftOnly", "system.updateShellMenuConfig", "true", "仅在按住 Shift 右键时显示（保持右键菜单清爽）", "Show Only on Shift+Right-Click", "减少日常右键菜单项数量，按住 Shift 即现", "Require holding Shift to display menu item", "shiftOnly")
        .with_dep("fl-ctx-en", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用系统右键菜单集成", "Enable Context Menu Integration first"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 13. Picasa 看图器 (picasa_viewer) — domain 统一 "picasa", picasaViewer.updateSettings
    // ═══════════════════════════════════════════════════════════════════════════
    def_choice!("pic-zoom", "picasa_viewer", "", "看图器默认打开行为", "Viewer Behavior", SettingLevel::Essential, "picasa", "defaultZoomMode", "picasaViewer.updateSettings", "\"auto_dpi\"", PICASA_ZOOM_CHOICES, "图片打开默认缩放模式", "Default Zoom Mode", "支持智能 DPI、100%~400% 定倍像素或自适应视口", "Initial zoom level on open", "picasa zoom auto_dpi fit"),
    def_choice!("pic-win", "picasa_viewer", "", "看图器默认打开行为", "Viewer Behavior", SettingLevel::Essential, "picasa", "defaultWindowMode", "picasaViewer.updateSettings", "\"overlay\"", PICASA_WIN_CHOICES, "默认启动窗口形态", "Default Window Mode", "经典无边框浮动悬浮层或独立标准窗口模式", "Floating overlay or standalone window", "picasa window mode overlay windowed"),
    SettingDef {
        id: "pic-ctx-open",
        page_id: "picasa_viewer",
        tab_id: "",
        section_zh: "看图器默认打开行为",
        section_en: "Viewer Behavior",
        level: SettingLevel::Standard,
        kind: ControlKind::Toggle,
        domain: "picasa",
        field_path: "contextMenuOpenImage",
        rpc_method: "picasaViewer.updateSettings",
        default_json: "false",
        label_key: "picasa.contextMenuOpenImageTitle",
        desc_key: "picasa.contextMenuOpenImageDesc",
        fallback_zh: "资源管理器图片右键「用 Picasa 看图器打开」",
        fallback_en: "Explorer Image Right-Click \"Open with Picasa Viewer\"",
        desc_fallback_zh: "无需接管系统默认图片关联，按需通过图片右键菜单用 Picasa 极速看图（默认关闭，同类型启用多项时自动收进 Tools3000 子菜单）",
        desc_fallback_en: "Open images in Picasa Viewer on demand from Explorer right-click menu without changing default file associations (off by default)",
        keywords: "contextMenuOpenImage context menu explorer image right click picasa viewer open youjian caidan tupian kantu 右键菜单 图片 Picasa 看图器 打开",
        min_val: 0,
        max_val: 0,
        step_val: 1,
        unit: "",
        choices: &[],
        hotkey_or_action: "",
        secondary_action: "",
        danger_action: false,
        depends_on: None,
        locked_by_flag: None,
    },

    // ═══════════════════════════════════════════════════════════════════════════
    // 14. 按键回显 (keycast) — keycast.updateSettings（总启停收归「功能模块」）
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("kc-show-keyboard", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Essential, "keycast", "showKeyboard", "keycast.updateSettings", "true", "键盘回显", "Keyboard Echo", "在屏幕上实时展示按下的快捷键与键盘按键胶囊", "Display pressed keyboard shortcuts and keystrokes on screen", "keycast showKeyboard keyboard")
        .with_i18n_keys("keycast.showKeyboard", "keycast.showKeyboardDesc"),
    def_toggle!("kc-show-mouse", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Essential, "keycast", "showMouse", "keycast.updateSettings", "true", "鼠标回显（拟物矢量鼠标）", "Mouse Echo (Vector Mouse)", "通过纯矢量拟物鼠标实时呈现左键、右键、中键与滚轮上滑/下滑", "Show left/right/middle clicks and scroll up/down via a vector mouse", "keycast showMouse mouse wheel click")
        .with_i18n_keys("keycast.showMouse", "keycast.showMouseDesc"),
    def_hotkey!("kc-hk-toggle", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Essential, "Toggle Keycast", "快速开关按键回显快捷键", "Toggle Keycast Shortcut", "演示途中一键开启或关闭按键可视化", "Quickly toggle keycast on/off", "keycast hotkey"),
    def_choice!("kc-filter", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Essential, "keycast", "filterMode", "keycast.updateSettings", "\"smart_shortcuts\"", KEYCAST_FILTER_CHOICES, "按键过滤模式", "Keystroke Filter Mode", "智能仅显组合快捷键（打字不刷屏）或显示全部按键", "Filter which keystrokes appear", "keycast filterMode")
        .with_dep("kc-show-keyboard", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先开启「键盘回显」", "Enable 'Keyboard Echo' first"),
    def_toggle!("kc-fn", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Standard, "keycast", "includeFunctionKeys", "keycast.updateSettings", "false", "包含功能键 (F1~F12 / Esc / Enter)", "Include Function Keys", "单独按下功能键时也展示回显", "Show standalone F1-F12/Esc/Enter keys", "includeFunctionKeys")
        .with_dep("kc-filter", DepCondition::NotEquals("all_keys"), DepUnmetBehavior::Hide, "全部按键模式已自动包含所有功能键", "All Keys mode already includes all function keys"),
    def_toggle!("kc-bypass-fs", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Standard, "keycast", "autoBypassFullscreen", "keycast.updateSettings", "true", "全屏游戏自动静默（PPT 演示保留）", "Auto-Bypass Fullscreen Games", "防游戏画面遮挡干扰", "Hide in fullscreen games", "keycast fullscreen"),

    def_toggle!("kc-merge", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "mergeRecentKeys", "keycast.updateSettings", "true", "连击相同按键自动合并计数 (x2 / x3)", "Merge Repeated Keys", "连续敲击同一按键时以角标计数更清爽", "Combine repeated presses with counter", "mergeRecentKeys")
        .with_dep("kc-show-keyboard", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先开启「键盘回显」", "Enable 'Keyboard Echo' first"),
    def_int!("kc-merge-ms", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Advanced, "keycast", "mergeTimeoutMs", "keycast.updateSettings", "1200", 300, 5000, 100, "ms", "连击合并时间窗口", "Merge Timeout Window", "在此间隔内连续按键将同行合并展示（300~5000 ms）", "Time window for merging consecutive keystrokes", "mergeTimeoutMs")
        .with_dep("kc-merge", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启连击相同按键自动合并", "Enable Repeat Key Merging first"),
    def_int!("kc-duration", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "displayDurationMs", "keycast.updateSettings", "2500", 500, 10000, 500, "ms", "按键胶囊停留时长", "Display Duration", "松开按键后停留在屏幕上的毫秒数（500~10000 ms）", "How long HUD remains visible", "displayDurationMs"),
    def_int!("kc-fontsize", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "fontSize", "keycast.updateSettings", "36", 12, 64, 2, "px", "键帽字体大小", "Font Size", "大屏投屏演示时可适当调大字号（12~64 px）", "Keycap font size (12-64 px)", "keycast fontSize"),
    def_int!("kc-opacity", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "opacity", "keycast.updateSettings", "80", 20, 100, 5, "%", "浮层整体不透明度", "HUD Opacity", "调节背景胶囊透光程度（20~100%）", "HUD opacity percent", "keycast opacity"),
    def_int!("kc-mod-opa", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "modifierKeycapOpacity", "keycast.updateSettings", "50", 0, 100, 2, "%", "修饰键帽底色不透明度", "Modifier Keycap Opacity", "调节 Ctrl/Alt/Shift 修饰键微晶底色浓度（0~100%）", "Background opacity of modifier keycaps", "modifierKeycapOpacity")
        .with_dep("kc-show-keyboard", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先开启「键盘回显」", "Enable 'Keyboard Echo' first"),
    def_color!("kc-txt-col", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "textColor", "keycast.updateSettings", "\"#FFFFFF\"", "键帽文字颜色", "Text Color", "自定义按键文字前景色（auto 跟随主题强调色）", "Keycap label color", "keycast textColor"),
    def_color!("kc-bg-col", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "backgroundColor", "keycast.updateSettings", "\"#1c1c22\"", "浮层背景色", "Background Color", "自定义胶囊背景底色", "HUD capsule background", "keycast backgroundColor"),
    def_color!("kc-mod-col", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "modifierKeycapColor", "keycast.updateSettings", "\"auto\"", "修饰键帽高亮色 (Ctrl/Alt/Shift)", "Modifier Key Color", "设为 auto 自动跟随全局强调色，或自定义修饰键胶囊底色", "Accent color for modifier keycaps", "modifierKeycapColor"),
    def_color!("kc-mod-txt-col", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "modifierTextColor", "keycast.updateSettings", "\"auto\"", "修饰键文字颜色（智能高对比）", "Modifier Text Color", "设为 auto 自动依据修饰键底色亮度智能切换纯黑/纯白防看不清", "Auto high-contrast or custom text color for modifier keycaps", "modifierTextColor contrast")
        .with_dep("kc-show-keyboard", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先开启「键盘回显」", "Enable 'Keyboard Echo' first"),

    def_choice!("kc-anim-first", "keycast", "", "入场与物理动效", "Motion & Transitions", SettingLevel::Advanced, "keycast", "firstKeyAnim", "keycast.updateSettings", "\"slide\"", KEYCAST_ANIM_CHOICES, "首行按键入场动效", "First Key Animation", "新起一行按键胶囊首次出现时的入场过渡", "Entrance animation for the first keycap in a row", "firstKeyAnim")
        .with_dep("kc-show-keyboard", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先开启「键盘回显」", "Enable 'Keyboard Echo' first"),
    def_choice!("kc-anim-sub", "keycast", "", "入场与物理动效", "Motion & Transitions", SettingLevel::Advanced, "keycast", "subsequentKeyAnim", "keycast.updateSettings", "\"fade\"", KEYCAST_ANIM_CHOICES, "同行后续按键动效", "Subsequent Key Animation", "连续按键追加到同行末尾时的过渡动画", "Entrance animation for subsequent keycaps", "subsequentKeyAnim")
        .with_dep("kc-show-keyboard", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先开启「键盘回显」", "Enable 'Keyboard Echo' first"),
    def_toggle!("kc-anim-cascade", "keycast", "", "入场与物理动效", "Motion & Transitions", SettingLevel::Advanced, "keycast", "rowCascadeAnim", "keycast.updateSettings", "true", "换行时旧行物理级联平滑上推", "Row Cascade Push", "新起一行时历史行平滑上移让位", "Smoothly cascade previous rows when wrapping", "rowCascadeAnim")
        .with_dep("kc-show-keyboard", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先开启「键盘回显」", "Enable 'Keyboard Echo' first"),
    def_toggle!("kc-anim-exit", "keycast", "", "入场与物理动效", "Motion & Transitions", SettingLevel::Advanced, "keycast", "exitDriftAnim", "keycast.updateSettings", "true", "淡出时轻盈飘升消融动效", "Exit Drift Fade-Out", "按键胶囊停留结束时附带轻盈上飘淡出", "Gentle upward drift while fading out", "exitDriftAnim"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 15. 聚光灯与鼠标特效 (spotlight) — 3 子页签 (focus / annotator / mouse_fx)，总启停收归「功能模块」
    // ═══════════════════════════════════════════════════════════════════════════
    // Tab 1: focus（聚光灯与电影放大）
    def_hotkey!("spot-hk-trigger", "spotlight", "focus", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Essential, "Toggle Spotlight", "聚光灯 / 电影放大触发快捷键", "Toggle Spotlight Shortcut", "支持双击修饰键（默认 Double+Ctrl）或自定义组合键", "Shortcut to toggle spotlight or cinema zoom", "triggerHotkey Toggle Spotlight"),
    def_color!("spot-color", "spotlight", "focus", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "spotlightColor", "spotlight.updateSettings", "\"auto\"", "聚光灯光环颜色", "Spotlight Ring Color", "设为 auto 自动跟随系统/应用主题强调色", "Spotlight ring accent color or auto", "spotlightColor"),
    def_int!("spot-size", "spotlight", "focus", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "spotlightSize", "spotlight.updateSettings", "300", 80, 600, 20, "px", "聚光灯圆环直径", "Spotlight Diameter", "控制高亮可视圆圈大小（80~600 px）", "Diameter of spotlight circle", "spotlightSize"),
    def_int!("spot-anim-ms", "spotlight", "focus", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "animationDurationMs", "spotlight.updateSettings", "1000", 200, 3000, 100, "ms", "聚光灯聚焦动画时长", "Animation Duration", "控制聚光灯呼出与聚焦过渡时长", "Spotlight transition duration in ms", "animationDurationMs"),
    def_choice!("spot-hold-ms", "spotlight", "focus", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "holdDurationMs", "spotlight.updateSettings", "0", SPOT_HOLD_CHOICES, "自动保持停留时长（0 为常亮）", "Auto-Hold Duration (0=Manual)", "设为常亮或 0.8s/1.5s/3s/5s 自动退出", "Auto dismiss delay; 0 keeps active until dismissed", "holdDurationMs"),
    def_toggle!("spot-shake", "spotlight", "focus", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "triggerShakeMouse", "spotlight.updateSettings", "false", "快速晃动鼠标自动定位光标", "Shake Mouse to Locate Cursor", "多屏找不到鼠标时快速摇晃一下立即聚焦高亮", "Quickly shake mouse to highlight cursor", "triggerShakeMouse"),
    def_int!("spot-shake-th", "spotlight", "focus", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Advanced, "spotlight", "shakeThreshold", "spotlight.updateSettings", "4", 3, 20, 1, "", "晃动定位折返次数阈值", "Shake Reversal Threshold", "数值越大越不容易在快速画图或游戏中误触发（3~20）", "Direction reversals required to trigger shake locate", "shakeThreshold")
        .with_dep("spot-shake", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启晃动鼠标定位光标", "Enable Shake Mouse to Find Cursor first"),
    def_int!("spot-shake-dist", "spotlight", "focus", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Advanced, "spotlight", "shakeMinDistance", "spotlight.updateSettings", "400", 100, 2000, 50, "px", "晃动定位最小累计行程", "Shake Min Distance", "触发光标定位所需的最小累计移动距离（100~2000）", "Minimum cursor travel distance to trigger shake locate", "shakeMinDistance")
        .with_dep("spot-shake", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启晃动鼠标定位光标", "Enable Shake Mouse to Find Cursor first"),
    def_toggle!("spot-bypass-fs", "spotlight", "focus", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "autoBypassFullscreen", "spotlight.updateSettings", "true", "全屏游戏自动静默特效", "Auto-Bypass Fullscreen Games", "防全屏游戏内误触（PPT 演示保留）", "Pause FX in fullscreen games", "spotlight fullscreen"),
    def_float!("spot-zoom-lvl", "spotlight", "focus", "平滑放大镜参数", "Cinema Zoom Tuning", SettingLevel::Standard, "spotlight", "zoomLevel", "spotlight.updateSettings", "2.0", 125, 400, 25, "x", "平滑放大镜默认倍率", "Zoom Magnification", "放大模式下支持滚轮无级微调（1.25x ~ 4.00x）", "Default cinema zoom magnification (1.25x - 4.00x)", "zoomLevel")
        .with_domain_dep("spotlight", "doubleCtrlMode", DepCondition::OneOf(&["cinema_zoom", "cinema_zoom_ring"]), DepUnmetBehavior::Hide, "仅在电影级平滑放大模式下生效", "Only active in Smooth Zoom mode"),
    def_toggle!("spot-zoom-follow", "spotlight", "focus", "平滑放大镜参数", "Cinema Zoom Tuning", SettingLevel::Standard, "spotlight", "zoomFollowCursor", "spotlight.updateSettings", "true", "放大镜画面实时跟随光标平移", "Zoom Follows Cursor", "移动鼠标平滑跟拍局部细节", "Pan magnified viewport with cursor", "zoomFollowCursor")
        .with_domain_dep("spotlight", "doubleCtrlMode", DepCondition::OneOf(&["cinema_zoom", "cinema_zoom_ring"]), DepUnmetBehavior::Hide, "仅在电影级平滑放大模式下生效", "Only active in Smooth Zoom mode"),
    def_toggle!("spot-zoom-wheel", "spotlight", "focus", "平滑放大镜参数", "Cinema Zoom Tuning", SettingLevel::Standard, "spotlight", "zoomWheelAdjust", "spotlight.updateSettings", "true", "放大期间支持滚轮实时调节倍率", "Scroll Wheel Adjusts Zoom", "处于电影级放大态时滚动鼠标滚轮无级缩放", "Adjust magnification live with mouse wheel", "zoomWheelAdjust")
        .with_domain_dep("spotlight", "doubleCtrlMode", DepCondition::OneOf(&["cinema_zoom", "cinema_zoom_ring"]), DepUnmetBehavior::Hide, "仅在电影级平滑放大模式下生效", "Only active in Smooth Zoom mode"),

    // Tab 2: annotator（屏幕画图与标注）
    def_hotkey!("spot-hk-annotator", "spotlight", "annotator", "屏幕实时画图与标注", "Screen Drawing & Live Annotation", SettingLevel::Essential, "Toggle Screen Annotator", "屏幕实时画图 / 标注触发快捷键", "Toggle Screen Drawing Shortcut", "一键在桌面开启或退出实时标注画板（默认 Ctrl+Alt+D）", "Start or toggle real-time on-screen drawing overlay (default Ctrl+Alt+D)", "Toggle Screen Annotator draw annotate whiteboard"),
    def_float!("spot-annotator-hl-opacity", "spotlight", "annotator", "屏幕实时画图与标注", "Screen Drawing & Live Annotation", SettingLevel::Standard, "screenAnnotator", "highlighterOpacity", "screenAnnotator.updateSettings", "0.36", 15, 75, 5, "%", "荧光笔不透明度", "Highlighter Opacity", "控制屏幕荧光笔半透明浓度（15%~75%）", "Control semi-transparent tint of the screen highlighter (15%-75%)", "highlighterOpacity screen annotator draw"),

    // Tab 3: mouse_fx（点击波纹与鼠标轨迹）
    def_color!("spot-l-col", "spotlight", "mouse_fx", "点击水波纹与流光轨迹配色", "Click Ripple & Trail Colors", SettingLevel::Standard, "spotlight", "leftClickColor", "spotlight.updateSettings", "\"auto\"", "左键点击波纹颜色", "Left-Click Color", "区分左键点击动作（auto 跟随强调色）", "Left click ripple color", "leftClickColor")
        .with_domain_dep("spotlight", "clickRippleEnabled", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启鼠标点击水波纹", "Enable Click Ripple Effect first"),
    def_color!("spot-r-col", "spotlight", "mouse_fx", "点击水波纹与流光轨迹配色", "Click Ripple & Trail Colors", SettingLevel::Standard, "spotlight", "rightClickColor", "spotlight.updateSettings", "\"#fb7185\"", "右键点击波纹颜色", "Right-Click Color", "区分右键点击动作", "Right click ripple color", "rightClickColor")
        .with_domain_dep("spotlight", "clickRippleEnabled", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启鼠标点击水波纹", "Enable Click Ripple Effect first"),
    def_color!("spot-m-col", "spotlight", "mouse_fx", "点击水波纹与流光轨迹配色", "Click Ripple & Trail Colors", SettingLevel::Standard, "spotlight", "middleClickColor", "spotlight.updateSettings", "\"#fbbf24\"", "中键点击波纹颜色", "Middle-Click Color", "区分中键点击动作", "Middle click ripple color", "middleClickColor")
        .with_domain_dep("spotlight", "clickRippleEnabled", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启鼠标点击水波纹", "Enable Click Ripple Effect first"),
    def_choice!("spot-trail-cmode", "spotlight", "mouse_fx", "点击水波纹与流光轨迹配色", "Click Ripple & Trail Colors", SettingLevel::Standard, "spotlight", "mouseTrailColorMode", "spotlight.updateSettings", "\"rainbow\"", SPOT_TRAIL_COLOR_MODE_CHOICES, "流光轨迹色彩模式", "Trail Color Scheme", "幻彩光谱自动渐变或统一跟随应用主题强调色", "Rainbow spectrum or brand accent tint", "mouseTrailColorMode")
        .with_domain_dep("spotlight", "mouseTrailEnabled", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启鼠标移动流光轨迹", "Enable Cursor Trail Effect first"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 16. 远程控制增强 (remote_boost) — remote.updateSettings（总启停收归「功能模块」）
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("rem-tunnel", "remote_boost", "", "远程桌面核心增强", "Remote Boost Core", SettingLevel::Essential, "remote", "hotkeyTunnelEnabled", "remote.updateSettings", "true", "远控热键直通隧道", "Hotkey Passthrough Tunnel", "远程桌面在前台时自动放行组合键直达远端主机", "Pass hotkeys directly into remote desktop", "hotkeyTunnelEnabled"),
    def_toggle!("rem-flush-en", "remote_boost", "", "远程桌面核心增强", "Remote Boost Core", SettingLevel::Standard, "remote", "emergencyFlushEnabled", "remote.updateSettings", "true", "启用防卡键急救冲刷", "Enable Stuck-Key Flush", "远控切回本地后 Ctrl/Alt/Win 卡死时一键释放全部修饰键", "Unstick Ctrl/Alt/Shift/Win modifiers instantly", "emergencyFlushEnabled"),
    def_toggle!("rem-dbl-rctrl", "remote_boost", "", "远程桌面核心增强", "Remote Boost Core", SettingLevel::Standard, "remote", "doubleRightCtrlTrigger", "remote.updateSettings", "false", "双击右侧 Ctrl 瞬间释放卡住按键", "Double Right-Ctrl Emergency Flush", "单手快速双击右 Ctrl 即可解救卡键", "Tap Right-Ctrl twice to flush stuck keys", "doubleRightCtrlTrigger")
        .with_dep("rem-flush-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用防卡键急救冲刷", "Enable Stuck-Key Flush first"),
    def_text!("rem-shortcut", "remote_boost", "", "远程桌面核心增强", "Remote Boost Core", SettingLevel::Standard, "remote", "emergencyShortcut", "remote.updateSettings", "\"Ctrl+Alt+Backspace\"", "一键急救冲刷快捷键", "Emergency Flush Shortcut", "默认 Ctrl+Alt+Backspace，点击键帽可直接重录", "Shortcut to flush stuck modifier keys", "emergencyShortcut")
        .with_dep("rem-flush-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用防卡键急救冲刷", "Enable Stuck-Key Flush first"),
    def_toggle!("rem-ime", "remote_boost", "", "远程桌面核心增强", "Remote Boost Core", SettingLevel::Standard, "remote", "imeSanitizerEnabled", "remote.updateSettings", "true", "远控切回自动净化本地输入法状态", "IME State Sanitizer", "防止从远端切回本机时中文输入法错乱失灵", "Sanitize local IME state when leaving remote window", "imeSanitizerEnabled"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 17. 待办清单 (todo) — 真实全局快捷键 SSOT
    // ═══════════════════════════════════════════════════════════════════════════
    def_hotkey!("todo-hk-open", "todo", "", "待办快捷键", "To Do Shortcuts", SettingLevel::Essential, "Open To Do", "呼出待办清单主窗口快捷键", "Open To Do Shortcut", "随时一键唤醒独立待办任务清单并记录灵感（默认 Alt+Shift+D）", "Open standalone To Do window anywhere (default Alt+Shift+D)", "todo shortcut daiban alt+shift+d"),
    def_hotkey!("todo-hk-quick", "todo", "", "待办快捷键", "To Do Shortcuts", SettingLevel::Standard, "Quick Add Todo", "极速添加一条待办快捷键", "Quick Add To Do Shortcut", "不打断当前工作流，弹出轻量快速录入框记下待办", "Quickly capture a new task without switching context", "todo quick add shortcut daiban"),
];
