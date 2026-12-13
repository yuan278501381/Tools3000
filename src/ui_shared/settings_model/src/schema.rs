// ─────────────────────────────────────────────────────────────────────────────
// schema.rs — 全量 24 页设置中心真后端 RPC 契约单一事实源 (SSOT)
//
// 铁律:
//   1. 100% 绑定原版真实 C++ *.getSettings / *.updateSettings / *.saveSettings RPC 契约，
//      彻底消灭裸 config.set 与猜测错位键名；
//   2. 视图模式（简洁 Simple / 标准 Standard / 高级 Advanced）仅控制设置展示层级，
//      绝对不允许调用 plugins.setEnabled 擅自开关任何功能模块；
//   3. 侧边栏严格自动隐藏用户已停用的功能模块，并在全局搜索命中时提示一键启用；
//   4. 全库 0 处「极客」字样、0 处原生 Unicode Emoji。
// ─────────────────────────────────────────────────────────────────────────────

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

use crate::i18n::SettingsI18n;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageCategory {
    System,
    CoreTools,
    Insights,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SettingLevel {
    Essential = 0, // 简洁/标准/高级均直显
    Standard = 1,  // 标准/高级直显，简洁折叠
    Advanced = 2,  // 仅高级模式直显，简洁/标准折叠至「展开高级选项」
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsViewMode {
    Simple,
    Standard,
    Advanced,
}

impl SettingsViewMode {
    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "simple" | "minimal" => Self::Simple,
            "advanced" | "power" | "power_user" => Self::Advanced,
            _ => Self::Standard,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Simple => "simple",
            Self::Standard => "standard",
            Self::Advanced => "advanced",
        }
    }

    pub fn max_direct_level(self) -> SettingLevel {
        match self {
            Self::Simple => SettingLevel::Essential,
            Self::Standard => SettingLevel::Standard,
            Self::Advanced => SettingLevel::Advanced,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    Toggle,
    Choice,
    IntStepper,
    TextInput,
    PathPicker,
    ColorPicker,
    HotkeyRow,
    ActionRow,
    InfoBanner,
}

#[derive(Debug, Clone, Copy)]
pub struct ChoiceOption {
    pub value: &'static str,
    pub label_key: &'static str,
    pub fallback_zh: &'static str,
    pub fallback_en: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct PageDef {
    pub id: &'static str,
    pub label_key: &'static str,
    pub subtitle_key: &'static str,
    pub fallback_zh: &'static str,
    pub fallback_en: &'static str,
    pub sub_fallback_zh: &'static str,
    pub sub_fallback_en: &'static str,
    pub category: PageCategory,
    pub icon_id: &'static str,
    pub tone_hex: &'static str,
    pub requires_plugin: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub struct PageTabDef {
    pub page_id: &'static str,
    pub id: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub icon_id: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct SettingDef {
    pub id: &'static str,
    pub page_id: &'static str,
    /// 空字符串表示页面无子页签或在所有子页签均不分区
    pub tab_id: &'static str,
    pub section_zh: &'static str,
    pub section_en: &'static str,
    pub level: SettingLevel,
    pub kind: ControlKind,
    /// 所属域缓存名（如 "general", "capture", "recording", "ocr", "translate",
    /// "clipboard", "gesture", "hotcorner", "text_expander", "window_manager",
    /// "keyboard_remapper", "search", "dialog", "file_locksmith", "picasa",
    /// "keycast", "spotlight", "remote"）
    pub domain: &'static str,
    /// 该域 JSON 中的点路径（如 "copyToClipboard" 或 "quickSwitch.replaceAltTab"）
    pub field_path: &'static str,
    /// 写回 C++ 后端的真实专用 RPC 方法名
    pub rpc_method: &'static str,
    pub default_json: &'static str,
    pub label_key: &'static str,
    pub desc_key: &'static str,
    pub fallback_zh: &'static str,
    pub fallback_en: &'static str,
    pub desc_fallback_zh: &'static str,
    pub desc_fallback_en: &'static str,
    pub keywords: &'static str,
    pub min_val: i32,
    pub max_val: i32,
    pub step_val: i32,
    pub unit: &'static str,
    pub choices: &'static [ChoiceOption],
    /// HotkeyRow 专用后端热键名，或 ActionRow 专用动作按钮文案
    pub hotkey_or_action: &'static str,
    /// 次级按钮文案（如路径选择器的“打开目录”或双按钮行）
    pub secondary_action: &'static str,
    pub danger_action: bool,
}

pub const PAGES: &[PageDef] = &[
    // ── 系统设置 (5 页，含动作流与待办清单) ───────────────────────────────────
    PageDef { id: "general", label_key: "nav.settings", subtitle_key: "navSubtitle.general", fallback_zh: "常规设置", fallback_en: "General", sub_fallback_zh: "启动权限、外观语言、默认文件管理器、云端备份与日志诊断", sub_fallback_en: "Startup, appearance, file manager, cloud backup & logs", category: PageCategory::System, icon_id: "settings", tone_hex: "#64748b", requires_plugin: None },
    PageDef { id: "plugins", label_key: "nav.plugins", subtitle_key: "navSubtitle.plugins", fallback_zh: "功能模块", fallback_en: "Modules", sub_fallback_zh: "自由启用或停用各项工具模块，停用模块零后台占用并自动隐藏侧栏入口", sub_fallback_en: "Enable or disable modules freely; disabled modules hide from sidebar", category: PageCategory::System, icon_id: "boxes", tone_hex: "#6366f1", requires_plugin: None },
    PageDef { id: "hotkeys", label_key: "nav.hotkeys", subtitle_key: "navSubtitle.hotkeys", fallback_zh: "快捷键一览", fallback_en: "Shortcuts", sub_fallback_zh: "统一管理全站 38+ 条全局快捷键、单键排除应用与功能内热键", sub_fallback_en: "Manage all global shortcuts, per-hotkey exclusions & contextual keys", category: PageCategory::System, icon_id: "command", tone_hex: "#0ea5e9", requires_plugin: None },
    PageDef { id: "workflows", label_key: "", subtitle_key: "", fallback_zh: "动作流与超级面板", fallback_en: "Workflows & Super Panel", sub_fallback_zh: "自由编排 4 段式多模态动作流、静默原位翻译替换与上下文超级面板", sub_fallback_en: "Compose custom multi-step action pipelines & context-aware Super Panel", category: PageCategory::System, icon_id: "workflow", tone_hex: "#8b5cf6", requires_plugin: None },
    PageDef { id: "todo", label_key: "", subtitle_key: "", fallback_zh: "待办清单 (To Do)", fallback_en: "To Do List", sub_fallback_zh: "可独立固定到 Windows 任务栏的纯原生待办应用与快速录入", sub_fallback_en: "Standalone native Rust SQLite To Do app pin-ready for taskbar", category: PageCategory::System, icon_id: "square-check-big", tone_hex: "#2563eb", requires_plugin: None },
    // ── 核心效率工具 (16 页，停用自动隐藏) ────────────────────────────────────
    PageDef { id: "capture", label_key: "nav.capture", subtitle_key: "navSubtitle.capture", fallback_zh: "截图与录屏", fallback_en: "Capture & Record", sub_fallback_zh: "截图输出、美化外壳、贴图分组、固定选区、录屏音频与演播室水印", sub_fallback_en: "Screenshot, beauty shell, pins, regions, recording & studio watermark", category: PageCategory::CoreTools, icon_id: "camera", tone_hex: "#f43f5e", requires_plugin: Some("capture") },
    PageDef { id: "history", label_key: "nav.history", subtitle_key: "navSubtitle.history", fallback_zh: "截图历史", fallback_en: "Capture History", sub_fallback_zh: "浏览近期截图缩略图，一键重新贴图、复制、另存或清理", sub_fallback_en: "Browse recent screenshots to pin, copy, save or remove", category: PageCategory::CoreTools, icon_id: "history", tone_hex: "#06b6d4", requires_plugin: Some("capture") },
    PageDef { id: "ocr", label_key: "nav.ocr", subtitle_key: "navSubtitle.ocr", fallback_zh: "文本识别与翻译", fallback_en: "OCR & Translate", sub_fallback_zh: "高精度离线 PP-OCRv6、三通道划词与截屏翻译及离线模型管理", sub_fallback_en: "Offline PP-OCRv6, multi-channel translation & offline model downloads", category: PageCategory::CoreTools, icon_id: "file-text", tone_hex: "#10b981", requires_plugin: Some("capture") },
    PageDef { id: "clipboard", label_key: "nav.clipboard", subtitle_key: "navSubtitle.clipboard", fallback_zh: "历史剪贴板", fallback_en: "Clipboard History", sub_fallback_zh: "5000 条 SQLite 持久化历史、顺序粘贴队列、多屏定位与隐私保护", sub_fallback_en: "5000-item SQLite history, paste queue, multi-monitor placement & privacy", category: PageCategory::CoreTools, icon_id: "clipboard-list", tone_hex: "#0ea5e9", requires_plugin: Some("clipboard") },
    PageDef { id: "gesture", label_key: "nav.gesture", subtitle_key: "navSubtitle.gesture", fallback_zh: "鼠标手势", fallback_en: "Mouse Gestures", sub_fallback_zh: "分应用作用域规则、17 触发器开关、手绘编辑画板、轨迹外观与识别算法", sub_fallback_en: "Scoped gesture rules, 17 triggers, stroke canvas, trail style & engine", category: PageCategory::CoreTools, icon_id: "mouse", tone_hex: "#8b5cf6", requires_plugin: Some("gesture") },
    PageDef { id: "hotcorner", label_key: "nav.hotcorner", subtitle_key: "navSubtitle.hotcorner", fallback_zh: "屏幕触发角", fallback_en: "Hot Corners", sub_fallback_zh: "将光标推至屏幕四角毫秒级触发内置动作或自定义系统组合键", sub_fallback_en: "Trigger commands or custom shortcuts when reaching screen corners", category: PageCategory::CoreTools, icon_id: "monitor-up", tone_hex: "#f59e0b", requires_plugin: Some("gesture") },
    PageDef { id: "text_expander", label_key: "nav.text_expander", subtitle_key: "navSubtitle.text_expander", fallback_zh: "快捷短语", fallback_en: "Text Expander", sub_fallback_zh: "自定义缩写展开、15 枚动态宏模板、体验沙盒与密码管理器避让", sub_fallback_en: "Abbreviation snippets, 15 dynamic macros, live sandbox & privacy guard", category: PageCategory::CoreTools, icon_id: "text-cursor-input", tone_hex: "#6366f1", requires_plugin: Some("text_expander") },
    PageDef { id: "window_manager", label_key: "nav.window_manager", subtitle_key: "navSubtitle.window_manager", fallback_zh: "窗口管理", fallback_en: "Window Manager", sub_fallback_zh: "SnapZones 磁吸分屏、Workspaces 多屏工作区、Quick Switch 与窗口轻工具", sub_fallback_en: "SnapZones layouts, Workspaces snapshots, Quick Switch & window tools", category: PageCategory::CoreTools, icon_id: "layout-grid", tone_hex: "#0ea5e9", requires_plugin: Some("window_manager") },
    PageDef { id: "keyboard_remapper", label_key: "nav.keyboard_remapper", subtitle_key: "navSubtitle.keyboard_remapper", fallback_zh: "键盘映射", fallback_en: "Keyboard Remapper", sub_fallback_zh: "分应用单键/快捷键重映射、CapsLock 超键层与 6 态输出动作", sub_fallback_en: "Per-app single/combo remapping, CapsLock super layer & 6 output actions", category: PageCategory::CoreTools, icon_id: "keyboard-remap", tone_hex: "#8b5cf6", requires_plugin: Some("keyboard_remapper") },
    PageDef { id: "search", label_key: "nav.search", subtitle_key: "navSubtitle.search", fallback_zh: "全局快速搜索", fallback_en: "Instant Search", sub_fallback_zh: "行为热键、排除目录、NTFS 服务监控、内存治理与 CLI/MCP 集成", sub_fallback_en: "Search hotkeys, exclusions, NTFS service, memory tuning & CLI/MCP", category: PageCategory::CoreTools, icon_id: "search", tone_hex: "#0284c7", requires_plugin: Some("search") },
    PageDef { id: "dialog_enhancer", label_key: "nav.dialog_enhancer", subtitle_key: "navSubtitle.dialog_enhancer", fallback_zh: "对话框助手", fallback_en: "Dialog Enhancer", sub_fallback_zh: "文件对话框快捷跳转、内嵌即打即搜、工作区收藏夹与分应用路径记忆", sub_fallback_en: "File dialog quick jump, inline search, favorites & per-app memory", category: PageCategory::CoreTools, icon_id: "folder-symlink", tone_hex: "#3b82f6", requires_plugin: Some("dialog_enhancer") },
    PageDef { id: "file_locksmith", label_key: "nav.file_locksmith", subtitle_key: "navSubtitle.file_locksmith", fallback_zh: "文件占用解锁", fallback_en: "File Locksmith", sub_fallback_zh: "右键菜单集成与一键检测/解除被进程锁定的文件或目录", sub_fallback_en: "Explorer context menu integration & instant file lock inspector", category: PageCategory::CoreTools, icon_id: "lock-open", tone_hex: "#f59e0b", requires_plugin: Some("file_locksmith") },
    PageDef { id: "picasa_viewer", label_key: "nav.picasa_viewer", subtitle_key: "navSubtitle.picasa_viewer", fallback_zh: "Picasa 看图器", fallback_en: "Picasa Viewer", sub_fallback_zh: "经典浮动极速看图行为与 41 种常规/RAW/HDR 图像格式关联", sub_fallback_en: "Floating instant image viewer preferences & 41 format associations", category: PageCategory::CoreTools, icon_id: "image", tone_hex: "#f97316", requires_plugin: Some("picasa_viewer") },
    PageDef { id: "keycast", label_key: "nav.keycast", subtitle_key: "navSubtitle.keycast", fallback_zh: "按键回显", fallback_en: "Keycast", sub_fallback_zh: "演示录屏快捷键可视化、过滤策略、6 方位显示器沙盘与样式动效", sub_fallback_en: "On-screen keystroke OSD, filtering, 6-position dock & styling", category: PageCategory::CoreTools, icon_id: "keyboard", tone_hex: "#eab308", requires_plugin: Some("keycast") },
    PageDef { id: "spotlight", label_key: "nav.spotlight", subtitle_key: "navSubtitle.spotlight", fallback_zh: "聚光灯与鼠标特效", fallback_en: "Spotlight & Mouse FX", sub_fallback_zh: "演示聚光灯与电影级平滑放大、10 种点击波纹与 9 种流光轨迹", sub_fallback_en: "Presentation spotlight, smooth zoom, 10 click ripples & 9 cursor trails", category: PageCategory::CoreTools, icon_id: "sparkles", tone_hex: "#ec4899", requires_plugin: Some("spotlight") },
    PageDef { id: "remote_boost", label_key: "nav.remote_boost", subtitle_key: "navSubtitle.remote_boost", fallback_zh: "远程控制增强", fallback_en: "Remote Boost", sub_fallback_zh: "远程桌面热键隧道直通、输入法防卡死、一键急救冲刷与客户端白名单", sub_fallback_en: "RDP/ToDesk hotkey tunnel, IME sanitizer, stuck-key flush & whitelist", category: PageCategory::CoreTools, icon_id: "cast", tone_hex: "#14b8a6", requires_plugin: Some("remote_boost") },
    // ── 洞察与关于 (3 页) ────────────────────────────────────────────────────
    PageDef { id: "stats", label_key: "nav.stats", subtitle_key: "navSubtitle.stats", fallback_zh: "按键统计", fallback_en: "Key Statistics", sub_fallback_zh: "今日/历史敲击指标、周期趋势与 104/87/60 键机械键盘热力图", sub_fallback_en: "Daily & lifetime stats, trend history & keyboard heatmap", category: PageCategory::Insights, icon_id: "bar-chart-3", tone_hex: "#22c55e", requires_plugin: None },
    PageDef { id: "performance", label_key: "nav.performance", subtitle_key: "navSubtitle.performance", fallback_zh: "性能与内存治理", fallback_en: "Performance & Memory", sub_fallback_zh: "实时物理内存监控、跨硬件自适应档案与 22 项按需生命周期策略", sub_fallback_en: "Live memory telemetry, adaptive hardware tier & 22 lifecycle policies", category: PageCategory::Insights, icon_id: "memory-stick", tone_hex: "#06b6d4", requires_plugin: None },
    PageDef { id: "about", label_key: "nav.about", subtitle_key: "navSubtitle.about", fallback_zh: "关于与更新", fallback_en: "About & Updates", sub_fallback_zh: "版本检查更新、离线更新日志、问题反馈、诊断日志与开源许可", sub_fallback_en: "Updates, offline release notes, feedback, logs & open-source license", category: PageCategory::Insights, icon_id: "info", tone_hex: "#6366f1", requires_plugin: None },
];

pub const PAGE_TABS: &[PageTabDef] = &[
    // Capture 4 Tabs
    PageTabDef { page_id: "capture", id: "screenshot", label_zh: "截图与标注", label_en: "Screenshot", icon_id: "camera" },
    PageTabDef { page_id: "capture", id: "pin_region", label_zh: "贴图与固定选区", label_en: "Pin & Regions", icon_id: "pin" },
    PageTabDef { page_id: "capture", id: "recording", label_zh: "屏幕录制", label_en: "Recording", icon_id: "video" },
    PageTabDef { page_id: "capture", id: "studio", label_zh: "演播室与水印", label_en: "Studio & Watermark", icon_id: "sparkles" },
    // OCR 3 Tabs
    PageTabDef { page_id: "ocr", id: "recognize", label_zh: "文字识别 (OCR)", label_en: "OCR Recognition", icon_id: "file-text" },
    PageTabDef { page_id: "ocr", id: "translate", label_zh: "划词与截屏翻译", label_en: "Translation", icon_id: "globe" },
    PageTabDef { page_id: "ocr", id: "models", label_zh: "离线模型管理", label_en: "Offline Models", icon_id: "download" },
    // Gesture 3 Tabs
    PageTabDef { page_id: "gesture", id: "rules", label_zh: "作用域与手势规则", label_en: "Scopes & Rules", icon_id: "mouse" },
    PageTabDef { page_id: "gesture", id: "appearance", label_zh: "轨迹外观与反馈", label_en: "Trail Style", icon_id: "palette" },
    PageTabDef { page_id: "gesture", id: "algorithm", label_zh: "识别算法与防误触", label_en: "Algorithm", icon_id: "sliders-horizontal" },
    // WindowManager 4 Tabs
    PageTabDef { page_id: "window_manager", id: "snap_zones", label_zh: "SnapZones 分屏", label_en: "SnapZones", icon_id: "layout-grid" },
    PageTabDef { page_id: "window_manager", id: "workspaces", label_zh: "Workspaces 工作区", label_en: "Workspaces", icon_id: "app-window" },
    PageTabDef { page_id: "window_manager", id: "quick_switch", label_zh: "Quick Switch 切窗", label_en: "Quick Switch", icon_id: "layers" },
    PageTabDef { page_id: "window_manager", id: "utilities", label_zh: "窗口轻工具与热键", label_en: "Utilities & Keys", icon_id: "wrench" },
    // Search 4 Tabs
    PageTabDef { page_id: "search", id: "general", label_zh: "行为与热键", label_en: "Behavior & Keys", icon_id: "search" },
    PageTabDef { page_id: "search", id: "service", label_zh: "排除与索引服务", label_en: "Exclusions & Service", icon_id: "database" },
    PageTabDef { page_id: "search", id: "integration", label_zh: "内存与 CLI/MCP", label_en: "Memory & CLI/MCP", icon_id: "terminal" },
    PageTabDef { page_id: "search", id: "syntax", label_zh: "搜索语法手册", label_en: "Syntax Guide", icon_id: "book-open" },
];

pub fn default_sub_tab(page_id: &str) -> &'static str {
    PAGE_TABS
        .iter()
        .find(|t| t.page_id == page_id)
        .map(|t| t.id)
        .unwrap_or("")
}

pub fn normalize_plugin_id(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "dialogenhancer" | "dialog_enhancer" => "dialog_enhancer".to_string(),
        "filelocksmith" | "file_locksmith" => "file_locksmith".to_string(),
        "textexpander" | "text_expander" => "text_expander".to_string(),
        "remote" | "remote_boost" => "remote_boost".to_string(),
        "picasaviewer" | "picasa_viewer" => "picasa_viewer".to_string(),
        "quicklook" | "quick_look" => "quick_look".to_string(),
        "windowmanager" | "window_manager" => "window_manager".to_string(),
        "keyboardremapper" | "keyboard_remapper" => "keyboard_remapper".to_string(),
        other => other.to_string(),
    }
}

/// 侧边栏可见性：系统与洞察页永显；核心效率工具页严格仅在模块已启用时展示，停用即隐藏
pub fn is_page_visible_in_sidebar(page: &PageDef, active_plugins: &HashSet<String>) -> bool {
    let Some(req) = page.requires_plugin else {
        return true;
    };
    active_plugins.contains(&normalize_plugin_id(req))
}

// ── 选项常量表 ────────────────────────────────────────────────────────────────
const FULLSCREEN_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "smart", label_key: "", fallback_zh: "智能模式（游戏静默/PPT 保留）", fallback_en: "Smart (Pause in Games, Keep in PPT)" },
    ChoiceOption { value: "strict_all", label_key: "", fallback_zh: "全屏严格静默", fallback_en: "Strict All Fullscreen" },
    ChoiceOption { value: "gesture_only", label_key: "", fallback_zh: "仅静默鼠标手势", fallback_en: "Gestures Only" },
    ChoiceOption { value: "off", label_key: "", fallback_zh: "关闭免打扰", fallback_en: "Off" },
];
const FONT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "内置思源黑体 500", fallback_en: "Bundled Noto Sans SC" },
    ChoiceOption { value: "system", label_key: "", fallback_zh: "系统默认字体", fallback_en: "System Default" },
];
const TRAY_THEME_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "system", label_key: "", fallback_zh: "跟随系统", fallback_en: "System" },
    ChoiceOption { value: "light", label_key: "", fallback_zh: "浅色", fallback_en: "Light" },
    ChoiceOption { value: "dark", label_key: "", fallback_zh: "深色", fallback_en: "Dark" },
    ChoiceOption { value: "color", label_key: "", fallback_zh: "原彩标志", fallback_en: "Brand Color" },
];
const TRAY_CLICK_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "double_click", label_key: "", fallback_zh: "双击打开设置", fallback_en: "Double-Click Settings" },
    ChoiceOption { value: "open_settings", label_key: "", fallback_zh: "单击打开设置", fallback_en: "Open Settings" },
    ChoiceOption { value: "open_menu", label_key: "", fallback_zh: "单击弹出托盘菜单", fallback_en: "Open Tray Menu" },
    ChoiceOption { value: "trigger_feature", label_key: "", fallback_zh: "单击直达快捷功能", fallback_en: "Trigger Feature" },
];
const TRAY_FEATURE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "screenshot", label_key: "", fallback_zh: "区域截图", fallback_en: "Screenshot" },
    ChoiceOption { value: "recording", label_key: "", fallback_zh: "屏幕录制", fallback_en: "Recording" },
    ChoiceOption { value: "ocr", label_key: "", fallback_zh: "截屏 OCR", fallback_en: "OCR" },
    ChoiceOption { value: "pin_paste", label_key: "", fallback_zh: "剪贴板贴图", fallback_en: "Pin Paste" },
    ChoiceOption { value: "clipboard", label_key: "", fallback_zh: "历史剪贴板", fallback_en: "Clipboard" },
    ChoiceOption { value: "search", label_key: "", fallback_zh: "全局秒搜", fallback_en: "Instant Search" },
    ChoiceOption { value: "translate", label_key: "", fallback_zh: "快速翻译", fallback_en: "Translate" },
    ChoiceOption { value: "pause_gesture", label_key: "", fallback_zh: "暂停/恢复手势", fallback_en: "Toggle Gesture" },
];
const LOG_LEVEL_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "trace", label_key: "", fallback_zh: "TRACE（全量）", fallback_en: "TRACE" },
    ChoiceOption { value: "debug", label_key: "", fallback_zh: "DEBUG（调试）", fallback_en: "DEBUG" },
    ChoiceOption { value: "info", label_key: "", fallback_zh: "INFO（推荐）", fallback_en: "INFO" },
    ChoiceOption { value: "warn", label_key: "", fallback_zh: "WARN（仅警告）", fallback_en: "WARN" },
    ChoiceOption { value: "error", label_key: "", fallback_zh: "ERROR（仅错误）", fallback_en: "ERROR" },
];
const LOG_DAYS_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "3", label_key: "", fallback_zh: "3 天", fallback_en: "3 Days" },
    ChoiceOption { value: "7", label_key: "", fallback_zh: "7 天（推荐）", fallback_en: "7 Days" },
    ChoiceOption { value: "14", label_key: "", fallback_zh: "14 天", fallback_en: "14 Days" },
    ChoiceOption { value: "30", label_key: "", fallback_zh: "30 天", fallback_en: "30 Days" },
    ChoiceOption { value: "0", label_key: "", fallback_zh: "永久保留", fallback_en: "Keep Forever" },
];
const CAP_FORMAT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "png", label_key: "", fallback_zh: "PNG（无损）", fallback_en: "PNG" },
    ChoiceOption { value: "jpg", label_key: "", fallback_zh: "JPG（轻量）", fallback_en: "JPG" },
    ChoiceOption { value: "webp", label_key: "", fallback_zh: "WebP", fallback_en: "WebP" },
    ChoiceOption { value: "bmp", label_key: "", fallback_zh: "BMP", fallback_en: "BMP" },
];
const BEAUTY_STYLE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "canvas", label_key: "", fallback_zh: "渐变美学画布", fallback_en: "Gradient Canvas" },
    ChoiceOption { value: "macos_window", label_key: "", fallback_zh: "macOS 窗口外壳", fallback_en: "macOS Window" },
];
const PIN_INTERACT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "text_first", label_key: "", fallback_zh: "选字优先（悬停即划词）", fallback_en: "Text First" },
    ChoiceOption { value: "drag_first", label_key: "", fallback_zh: "拖动优先（整图移动）", fallback_en: "Drag First" },
];
const PIN_BORDER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "soft_glow", label_key: "", fallback_zh: "柔和流光", fallback_en: "Soft Glow" },
    ChoiceOption { value: "vivid_glow", label_key: "", fallback_zh: "高对比鲜亮", fallback_en: "Vivid Glow" },
    ChoiceOption { value: "shadow_only", label_key: "", fallback_zh: "仅立体阴影", fallback_en: "Shadow Only" },
];
const PIN_DBLCLICK_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "edit", label_key: "", fallback_zh: "进入标注编辑", fallback_en: "Annotate" },
    ChoiceOption { value: "fold", label_key: "", fallback_zh: "折叠/展开缩略", fallback_en: "Fold / Unfold" },
    ChoiceOption { value: "close", label_key: "", fallback_zh: "关闭贴图", fallback_en: "Close Pin" },
];
const PIN_MIDCLICK_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "reset_scale", label_key: "", fallback_zh: "恢复 100% 原始尺寸", fallback_en: "Reset 100%" },
    ChoiceOption { value: "close", label_key: "", fallback_zh: "关闭贴图", fallback_en: "Close Pin" },
    ChoiceOption { value: "fold", label_key: "", fallback_zh: "折叠缩略", fallback_en: "Fold" },
];
const REGION_KEY_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "R", label_key: "", fallback_zh: "R 键", fallback_en: "R" },
    ChoiceOption { value: "`", label_key: "", fallback_zh: "` 反引号", fallback_en: "`" },
    ChoiceOption { value: "F2", label_key: "", fallback_zh: "F2", fallback_en: "F2" },
    ChoiceOption { value: "F4", label_key: "", fallback_zh: "F4", fallback_en: "F4" },
    ChoiceOption { value: "", label_key: "", fallback_zh: "禁用", fallback_en: "Disabled" },
];
const REC_FORMAT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "mp4_h264", label_key: "", fallback_zh: "MP4 (H.264 通用)", fallback_en: "MP4 (H.264)" },
    ChoiceOption { value: "mp4_h265", label_key: "", fallback_zh: "MP4 (H.265 高压缩)", fallback_en: "MP4 (H.265)" },
    ChoiceOption { value: "gif", label_key: "", fallback_zh: "GIF 动图", fallback_en: "GIF" },
    ChoiceOption { value: "webm_vp9", label_key: "", fallback_zh: "WebM (VP9)", fallback_en: "WebM (VP9)" },
];
const STUDIO_ZOOM_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "2d", label_key: "", fallback_zh: "2D 电影平滑推进", fallback_en: "2D Smooth" },
    ChoiceOption { value: "3d", label_key: "", fallback_zh: "3D 透视景深运镜", fallback_en: "3D Perspective" },
];
const STUDIO_PRESET_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "gentle", label_key: "", fallback_zh: "柔和", fallback_en: "Gentle" },
    ChoiceOption { value: "balanced", label_key: "", fallback_zh: "均衡", fallback_en: "Balanced" },
    ChoiceOption { value: "dynamic", label_key: "", fallback_zh: "动感", fallback_en: "Dynamic" },
];
const WATERMARK_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "tiled", label_key: "", fallback_zh: "全图平铺防盗", fallback_en: "Tiled" },
    ChoiceOption { value: "corner_text", label_key: "", fallback_zh: "角落文字署名", fallback_en: "Corner Text" },
    ChoiceOption { value: "image", label_key: "", fallback_zh: "品牌图片水印", fallback_en: "Logo Image" },
];
const OCR_ENGINE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "自动（优先离线 PP-OCRv6）", fallback_en: "Auto (Prefer PP-OCRv6)" },
    ChoiceOption { value: "ppocr_v4", label_key: "", fallback_zh: "强制离线高精度 PP-OCR", fallback_en: "Offline Deep PP-OCR" },
    ChoiceOption { value: "windows", label_key: "", fallback_zh: "Windows 系统内置 OCR", fallback_en: "Windows Built-in OCR" },
];
const OCR_PRES_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "workbench", label_key: "", fallback_zh: "工作台窗口（可编辑对比）", fallback_en: "Workbench" },
    ChoiceOption { value: "ephemeral", label_key: "", fallback_zh: "轻盈悬浮窗", fallback_en: "Floating Card" },
    ChoiceOption { value: "pin", label_key: "", fallback_zh: "贴图原位选字", fallback_en: "Pin Live Text" },
    ChoiceOption { value: "silent_copy", label_key: "", fallback_zh: "静默识别直写剪贴板", fallback_en: "Silent Copy" },
];
const TR_PRES_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "ephemeral", label_key: "", fallback_zh: "轻盈悬浮译文窗", fallback_en: "Floating Popup" },
    ChoiceOption { value: "workbench", label_key: "", fallback_zh: "双语对照工作台", fallback_en: "Workbench" },
    ChoiceOption { value: "pin", label_key: "", fallback_zh: "贴图原位覆盖译图", fallback_en: "In-Place Pin" },
];
const TR_LANG_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "zh-CN", label_key: "", fallback_zh: "简体中文", fallback_en: "Chinese (Simplified)" },
    ChoiceOption { value: "en", label_key: "", fallback_zh: "英语 (English)", fallback_en: "English" },
    ChoiceOption { value: "ja", label_key: "", fallback_zh: "日语 (日本語)", fallback_en: "Japanese" },
    ChoiceOption { value: "ko", label_key: "", fallback_zh: "韩语 (한국어)", fallback_en: "Korean" },
    ChoiceOption { value: "zh-TW", label_key: "", fallback_zh: "繁體中文", fallback_en: "Chinese (Traditional)" },
    ChoiceOption { value: "de", label_key: "", fallback_zh: "德语", fallback_en: "German" },
    ChoiceOption { value: "fr", label_key: "", fallback_zh: "法语", fallback_en: "French" },
    ChoiceOption { value: "es", label_key: "", fallback_zh: "西班牙语", fallback_en: "Spanish" },
    ChoiceOption { value: "ru", label_key: "", fallback_zh: "俄语", fallback_en: "Russian" },
];
const OCR_TIER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "mobile", label_key: "", fallback_zh: "轻量极速 (Mobile)", fallback_en: "Mobile Fast" },
    ChoiceOption { value: "server", label_key: "", fallback_zh: "服务端高精度 (Server)", fallback_en: "Server High-Accuracy" },
];
const CLIP_DENSITY_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "comfortable", label_key: "", fallback_zh: "宽松", fallback_en: "Comfortable" },
    ChoiceOption { value: "standard", label_key: "", fallback_zh: "标准", fallback_en: "Standard" },
    ChoiceOption { value: "compact", label_key: "", fallback_zh: "紧凑", fallback_en: "Compact" },
];
const CLIP_POS_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "follow_mouse", label_key: "", fallback_zh: "跟随光标", fallback_en: "Follow Mouse" },
    ChoiceOption { value: "remember_last", label_key: "", fallback_zh: "记住上次位置", fallback_en: "Remember Last" },
    ChoiceOption { value: "fixed", label_key: "", fallback_zh: "固定坐标", fallback_en: "Fixed" },
];
const INJECTED_MOUSE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "自动（兼容 VM/RDP）", fallback_en: "Auto (VM/RDP)" },
    ChoiceOption { value: "always", label_key: "", fallback_zh: "始终接受", fallback_en: "Always Accept" },
    ChoiceOption { value: "off", label_key: "", fallback_zh: "严格忽略", fallback_en: "Strictly Ignore" },
];
const GESTURE_TARGET_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "underPointer", label_key: "", fallback_zh: "光标下方窗口", fallback_en: "Under Pointer" },
    ChoiceOption { value: "foreground", label_key: "", fallback_zh: "当前活动前台窗口", fallback_en: "Foreground Window" },
];
const WEB_SEARCH_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "bing", label_key: "", fallback_zh: "Bing 必应", fallback_en: "Bing" },
    ChoiceOption { value: "google", label_key: "", fallback_zh: "Google", fallback_en: "Google" },
    ChoiceOption { value: "baidu", label_key: "", fallback_zh: "百度", fallback_en: "Baidu" },
    ChoiceOption { value: "duckduckgo", label_key: "", fallback_zh: "DuckDuckGo", fallback_en: "DuckDuckGo" },
];
const HOTCORNER_ACTION_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "none", label_key: "", fallback_zh: "无动作", fallback_en: "None" },
    ChoiceOption { value: "search", label_key: "", fallback_zh: "全局快速搜索", fallback_en: "Instant Search" },
    ChoiceOption { value: "screenshot", label_key: "", fallback_zh: "区域截图", fallback_en: "Screenshot" },
    ChoiceOption { value: "clipboard", label_key: "", fallback_zh: "历史剪贴板", fallback_en: "Clipboard" },
    ChoiceOption { value: "super_panel", label_key: "", fallback_zh: "呼出超级面板", fallback_en: "Super Panel" },
    ChoiceOption { value: "todo", label_key: "", fallback_zh: "打开待办清单", fallback_en: "Open To Do" },
    ChoiceOption { value: "task_view", label_key: "", fallback_zh: "任务视图 (Win+Tab)", fallback_en: "Task View" },
    ChoiceOption { value: "show_desktop", label_key: "", fallback_zh: "显示桌面 (Win+D)", fallback_en: "Show Desktop" },
    ChoiceOption { value: "lock_screen", label_key: "", fallback_zh: "锁定屏幕", fallback_en: "Lock Screen" },
    ChoiceOption { value: "hotkey", label_key: "", fallback_zh: "发送自定义快捷键", fallback_en: "Custom Hotkey" },
];
const SNAP_TRIGGER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "shift", label_key: "", fallback_zh: "按住 Shift 拖窗", fallback_en: "Hold Shift" },
    ChoiceOption { value: "right_click", label_key: "", fallback_zh: "拖窗时点击右键", fallback_en: "Right-Click Drag" },
    ChoiceOption { value: "edge", label_key: "", fallback_zh: "拖至屏幕边缘自动激活", fallback_en: "Screen Edge" },
];
const WS_UNMATCHED_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "keep", label_key: "", fallback_zh: "保留原状", fallback_en: "Keep" },
    ChoiceOption { value: "minimize", label_key: "", fallback_zh: "最小化到任务栏", fallback_en: "Minimize" },
    ChoiceOption { value: "minimize_to_tray", label_key: "", fallback_zh: "收纳至系统托盘", fallback_en: "Minimize to Tray" },
];
const QS_DENSITY_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "compact", label_key: "", fallback_zh: "紧凑", fallback_en: "Compact" },
    ChoiceOption { value: "comfortable", label_key: "", fallback_zh: "舒展", fallback_en: "Comfortable" },
];
const ALTDRAG_MOD_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "alt", label_key: "", fallback_zh: "Alt + 鼠标拖拽", fallback_en: "Alt + Drag" },
    ChoiceOption { value: "ctrl_alt", label_key: "", fallback_zh: "Ctrl + Alt + 拖拽", fallback_en: "Ctrl+Alt + Drag" },
];
const SEARCH_CAT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "all", label_key: "", fallback_zh: "全部结果", fallback_en: "All" },
    ChoiceOption { value: "app", label_key: "", fallback_zh: "应用程序", fallback_en: "Apps" },
    ChoiceOption { value: "doc", label_key: "", fallback_zh: "文档", fallback_en: "Documents" },
    ChoiceOption { value: "folder", label_key: "", fallback_zh: "文件夹", fallback_en: "Folders" },
];
const SEARCH_MEM_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "balanced", label_key: "", fallback_zh: "均衡（推荐）", fallback_en: "Balanced" },
    ChoiceOption { value: "low_memory", label_key: "", fallback_zh: "极省内存", fallback_en: "Low Memory" },
    ChoiceOption { value: "performance", label_key: "", fallback_zh: "极速常驻", fallback_en: "Performance" },
];
const SEARCH_ICON_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "native", label_key: "", fallback_zh: "原生系统图标", fallback_en: "Native Icons" },
    ChoiceOption { value: "vector", label_key: "", fallback_zh: "极简矢量图标", fallback_en: "Vector Icons" },
];
const DIALOG_RIBBON_POS_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "top", label_key: "", fallback_zh: "对话框顶部", fallback_en: "Top" },
    ChoiceOption { value: "bottom", label_key: "", fallback_zh: "对话框底部", fallback_en: "Bottom" },
];
const PICASA_ZOOM_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "fit", label_key: "", fallback_zh: "自适应窗口", fallback_en: "Fit to Window" },
    ChoiceOption { value: "actual", label_key: "", fallback_zh: "100% 原始像素", fallback_en: "Actual 100%" },
];
const PICASA_WIN_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "floating", label_key: "", fallback_zh: "经典浮动悬浮", fallback_en: "Classic Floating" },
    ChoiceOption { value: "fullscreen", label_key: "", fallback_zh: "全屏沉浸", fallback_en: "Fullscreen" },
];
const KEYCAST_FILTER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "smart_shortcuts", label_key: "", fallback_zh: "仅组合快捷键（推荐）", fallback_en: "Smart Shortcuts" },
    ChoiceOption { value: "with_single_modifiers", label_key: "", fallback_zh: "快捷键 + 单修饰键", fallback_en: "+ Single Modifiers" },
    ChoiceOption { value: "all_keys", label_key: "", fallback_zh: "显示全部按键", fallback_en: "All Keys" },
];
const SPOT_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "spotlight", label_key: "", fallback_zh: "经典暗角聚光灯", fallback_en: "Spotlight Dim" },
    ChoiceOption { value: "zoom", label_key: "", fallback_zh: "电影级平滑放大镜", fallback_en: "Smooth Cinema Zoom" },
];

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
        }
    };
}

/// 全量 24 页 100% 真后端 RPC 契约配置项矩阵（覆盖全部标量、下拉、数值、热键、路径、取色与操作）
pub const SETTINGS_SCHEMA: &[SettingDef] = &[
    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 常规设置 (general) — 完整 7 组真实字段
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("gen-autostart", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Essential, "general", "autoStart", "autoStart.set", "false", "开机自动启动", "Start with Windows", "登录后静默驻留系统托盘，延迟 10 秒零抢占磁盘 I/O", "Launch silently into tray after sign-in", "autostart boot startup kaiji ziqidong"),
    def_toggle!("gen-admin", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Standard, "general", "runAsAdmin", "general.updateSettings", "false", "以管理员权限运行", "Run as Administrator", "允许在任务管理器、终端等提权窗口上响应热键与手势", "Keep shortcuts and gestures active over elevated windows", "admin uac elevated guanliyuan"),
    def_toggle!("gen-min-tray", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Standard, "general", "minimizeToTray", "general.updateSettings", "true", "关闭设置窗最小化到托盘", "Minimize to Tray on Close", "点击关闭按钮时隐藏至托盘继续后台服务", "Hide to system tray instead of exiting", "minimize tray close tuopan"),
    def_choice!("gen-fullscreen", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Essential, "general", "fullscreenMode", "general.updateSettings", "\"smart\"", FULLSCREEN_CHOICES, "全屏免打扰策略", "Fullscreen Do Not Disturb", "玩全屏游戏时自动静默钩子并还键，同时在 PPT 演示中自动保留", "Pause hooks in fullscreen games while keeping PPT presentations working", "fullscreen game dnd ppt quanping youxi"),

    def_choice!("gen-font", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Advanced, "general", "fontFamily", "general.updateSettings", "\"auto\"", FONT_CHOICES, "界面显示字体", "Interface Font", "默认使用内置单文件思源黑体 500，防系统残缺字体劫持", "Defaults to bundled Noto Sans SC 500", "font typography noto ziti"),
    def_choice!("gen-tray-theme", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Standard, "general", "trayIconTheme", "general.updateSettings", "\"system\"", TRAY_THEME_CHOICES, "托盘图标风格", "Tray Icon Style", "自定义系统托盘区图标的明暗与配色形态", "Customize tray icon appearance", "tray icon theme tuopan tubiao"),
    def_choice!("gen-tray-click", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Standard, "general", "trayLeftClickAction", "general.updateSettings", "\"double_click\"", TRAY_CLICK_CHOICES, "左键点击托盘图标行为", "Tray Left-Click Action", "单击或双击系统托盘图标时触发的动作", "Action performed when left-clicking tray icon", "tray left click zuojian"),
    def_choice!("gen-tray-feature", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Advanced, "general", "trayLeftClickFeature", "general.updateSettings", "\"screenshot\"", TRAY_FEATURE_CHOICES, "左键直达快捷功能", "Tray Left-Click Feature", "当左键行为设为“直达快捷功能”时执行的具体工具", "Feature launched on left-click", "tray feature shortcut"),

    def_toggle!("gen-check-updates", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Standard, "general", "checkUpdates", "general.updateSettings", "true", "自动检查新版本更新", "Check for Updates Automatically", "定期向官方通道查询新版本并温和提醒", "Check official release channel automatically", "update version check gengxin"),
    def_toggle!("gen-auto-dl", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Advanced, "general", "autoDownloadUpdates", "general.updateSettings", "false", "检测到新版本后后台自动下载", "Auto-Download Updates", "闲时静默拉取签名安装包，就绪后一键安装", "Download signed installer in background", "auto download update"),
    def_toggle!("gen-beta", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Advanced, "general", "receiveBetaUpdates", "general.updateSettings", "false", "接收 Beta 预发布预览版", "Receive Beta Pre-Releases", "体验 v1.7.0-beta.x 纯原生预览通道", "Opt into beta preview releases", "beta prerelease preview"),
    def_toggle!("gen-changelog-upd", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Advanced, "general", "showChangelogOnUpdate", "general.updateSettings", "true", "更新后弹出版本更新日志", "Show Release Notes After Update", "升级后首次启动展示本版新特性摘要", "Show What's New dialog after upgrade", "changelog whatsnew"),
    def_toggle!("gen-privacy-ping", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Advanced, "general", "anonymousUpdatePing", "general.updateSettings", "true", "匿名版本统计心跳（零设备 ID）", "Anonymous Version Ping", "仅统计大版本号与架构，不含任何设备标识或个人隐私", "Aggregate version stats only with zero personal IDs", "privacy ping telemetry yinsi"),

    def_choice!("gen-log-level", "general", "", "诊断日志与本地迁移", "Diagnostics & Local Backup", SettingLevel::Advanced, "general", "logLevel", "general.updateSettings", "\"info\"", LOG_LEVEL_CHOICES, "日志记录级别", "Log Level", "排查疑难问题时可临时切换至 DEBUG 或 TRACE", "Adjust diagnostic log verbosity", "log level debug trace rizhi"),
    def_choice!("gen-log-days", "general", "", "诊断日志与本地迁移", "Diagnostics & Local Backup", SettingLevel::Advanced, "general", "logRetentionDays", "general.updateSettings", "\"7\"", LOG_DAYS_CHOICES, "日志自动保留天数", "Log Retention Days", "过期历史日志将在启动时自动清理释放空间", "Automatically prune old diagnostic logs", "log retention days"),
    def_action!("gen-act-config-io", "general", "", "诊断日志与本地迁移", "Diagnostics & Local Backup", SettingLevel::Standard, "导出配置", "导入配置", false, "本地配置导出与导入", "Export / Import Local Config", "将全部个人设置、热键与规则导出为 JSON 文件或从备份恢复", "Export or import full JSON configuration", "export import config backup daochu daoru"),
    def_action!("gen-act-logs", "general", "", "诊断日志与本地迁移", "Diagnostics & Local Backup", SettingLevel::Standard, "导出诊断日志", "打开日志目录", false, "诊断日志导出与目录定位", "Diagnostic Logs", "一键打包脱敏运行日志与环境信息用于排障反馈", "Export diagnostic logs or open log folder", "export logs folder zhenduan"),
    def_action!("gen-act-reset", "general", "", "重置与恢复", "Danger Zone", SettingLevel::Advanced, "重置所有设置", "", true, "恢复全部出厂默认设置", "Reset All Settings", "危险操作：将清空所有自定义配置并还原出厂默认值（需二次确认）", "Reset all settings back to factory defaults", "reset default danger chongzhi"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 截图与录屏 (capture) — 4 页签全量真实 RPC (capture.* + recording.* + ocr.*)
    // ═══════════════════════════════════════════════════════════════════════════
    // Tab 1: screenshot
    def_hotkey!("cap-hk-shot", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Essential, "Screenshot", "区域截图快捷键", "Screenshot Shortcut", "按下立即冻结屏幕并进入智能窗口探测与标注模式", "Capture screen area with smart window detection", "screenshot hotkey f1 jietu"),
    def_hotkey!("cap-hk-repeat", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Repeat Last Capture", "重复上次选区截图", "Repeat Last Capture", "按上一次框选的精确像素区域瞬间复截", "Re-capture the exact last selection", "repeat capture region"),
    def_action!("cap-act-try", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Essential, "立即体验截图", "", false, "快速测试截图与标注", "Try Screenshot Now", "即刻拉起原生 Direct2D 截图选区与标注工具栏", "Launch native screenshot overlay immediately", "try screenshot"),
    def_toggle!("cap-bypass-fs", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Advanced, "capture", "autoBypassFullscreen", "capture.updateSettings", "false", "全屏独占应用自动避让截图热键", "Bypass in Fullscreen Apps", "防止全屏游戏内误触截图热键", "Avoid triggering inside fullscreen games", "capture fullscreen bypass"),

    def_toggle!("cap-copy-clip", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Essential, "capture", "copyToClipboard", "capture.updateSettings", "true", "截图完成自动复制到剪贴板", "Auto-Copy to Clipboard", "确认或双击选区后立即写入系统剪贴板", "Copy captured image to clipboard on confirm", "copyToClipboard copy clipboard fuzhi"),
    def_toggle!("cap-save-file", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Essential, "capture", "saveToFile", "capture.updateSettings", "false", "同时自动保存到本地文件夹", "Auto-Save to Disk", "每次确认截图时自动按时间戳落盘一份图片", "Automatically save every capture to folder", "saveToFile auto save baocun"),
    def_path!("cap-save-dir", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Essential, "capture", "saveDirectory", "capture.updateSettings", "打开目录", "截图默认保存目录", "Screenshot Save Directory", "自动保存与快捷保存图片的默认目标文件夹", "Target folder for saved screenshots", "saveDirectory folder path mulu"),
    def_choice!("cap-format", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Essential, "capture", "format", "capture.updateSettings", "\"png\"", CAP_FORMAT_CHOICES, "默认图片格式", "Image Format", "无损 PNG 或高压缩 JPG / WebP", "Image encoding format", "format png jpg webp bmp"),
    def_int!("cap-quality", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Advanced, "capture", "quality", "capture.updateSettings", "95", 70, 100, 5, "%", "JPG / WebP 压缩质量", "Compression Quality", "数值越高画质越清晰，体积略增", "Lossy compression quality", "quality jpg webp"),
    def_toggle!("cap-sound", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Standard, "capture", "feedbackSoundEnabled", "capture.updateSettings", "false", "截图快门与操作音效总开关", "Capture Shutter Sound", "复制、保存或贴图完成时播放轻柔机械提示音", "Play subtle shutter feedback sound", "sound shutter feedback yinxiao"),
    def_toggle!("cap-sound-copy", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Advanced, "capture", "feedbackSoundCopy", "capture.updateSettings", "true", "复制成功提示音", "Sound on Copy", "复制到剪贴板时播放提示音", "Play sound when copying", "sound copy"),
    def_toggle!("cap-sound-save", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Advanced, "capture", "feedbackSoundSave", "capture.updateSettings", "true", "保存文件提示音", "Sound on Save", "保存文件到本地时播放提示音", "Play sound when saving", "sound save"),
    def_toggle!("cap-sound-paste", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Advanced, "capture", "feedbackSoundPaste", "capture.updateSettings", "true", "贴图生成提示音", "Sound on Pin", "生成桌面贴图时播放提示音", "Play sound when pinning", "sound pin"),

    def_toggle!("cap-detect-win", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "autoDetectWindow", "capture.updateSettings", "true", "智能窗口与 UI 控件自动吸附", "Auto-Detect Windows & Controls", "鼠标滑过自动高精度识别窗口边框与子元素", "Highlight windows and UI elements on hover", "autoDetectWindow window snap"),
    def_toggle!("cap-crosshair", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "showCrosshair", "capture.updateSettings", "true", "显示像素放大镜与十字准星", "Show Magnifier & Crosshair", "辅助逐像素对齐与 HEX/RGB 取色", "Show pixel loupe and crosshair", "crosshair magnifier color picker"),
    def_toggle!("cap-cursor", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "includeCursor", "capture.updateSettings", "false", "截图中包含鼠标指针", "Include Mouse Cursor", "在最终截图画面中保留当前鼠标光标", "Include cursor in captured image", "cursor pointer"),
    def_toggle!("cap-hints", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "showShortcutHints", "capture.updateSettings", "true", "截图界面底部快捷键提示条", "Show Shortcut Hints", "在选区界面温和展示常用快捷键提示", "Display inline shortcut hints", "shortcut hints"),

    def_toggle!("cap-beauty-en", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellEnabled", "capture.updateSettings", "false", "启用截图美化分享外壳", "Enable Beauty Shell", "为分享截图自动添加圆角阴影、渐变背景或 macOS 窗框", "Wrap screenshots with rounded shadow & gradient background", "beauty shell macos share meihua"),
    def_choice!("cap-beauty-style", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Advanced, "capture", "beautyShellStyle", "capture.updateSettings", "\"canvas\"", BEAUTY_STYLE_CHOICES, "美化外壳样式", "Shell Style", "纯渐变画布或拟真窗口标题栏外壳", "Canvas or macOS window frame", "beauty style"),
    def_int!("cap-beauty-pad", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Advanced, "capture", "beautyShellPadding", "capture.updateSettings", "32", 0, 64, 8, "px", "外边距留白", "Outer Padding", "截图四周背景画布的留白宽度", "Canvas outer padding", "beauty padding"),
    def_int!("cap-beauty-rad", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Advanced, "capture", "beautyShellRadius", "capture.updateSettings", "12", 0, 32, 4, "px", "内容圆角半径", "Corner Radius", "内嵌截图内容的圆角弧度", "Screenshot corner radius", "beauty radius"),

    // Tab 2: pin_region
    def_hotkey!("cap-hk-pin-paste", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Essential, "Pin Paste", "剪贴板直接贴图", "Pin Clipboard", "将剪贴板中的图片或文字直接贴在屏幕最前方", "Pin clipboard image or text onto screen", "pin paste f3 tietu"),
    def_hotkey!("cap-hk-pin-hide", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Standard, "Pin Hide All", "一键隐藏/恢复全部贴图", "Hide / Show All Pins", "临时隐藏屏幕全部贴图，再次按下原位恢复", "Toggle visibility of all pinned windows", "pin hide all"),
    def_hotkey!("cap-hk-pin-arrange", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Advanced, "Pin Arrange", "智能整齐排列贴图", "Arrange Pins", "按网格自动整理散落的多张贴图", "Auto-arrange all pinned images", "pin arrange"),
    def_toggle!("cap-pin-livetext", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Essential, "ocr", "liveTextOnPin", "ocr.updateSettings", "true", "贴图原位实况文本选字 (Live Text)", "Live Text Selection on Pins", "直接在贴图画面上像网页一样划选复制文字与识别二维码", "Select and copy text directly on pinned screenshots", "liveText pin ocr xuanzi"),
    def_choice!("cap-pin-mode", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinInteractionMode", "capture.updateSettings", "\"text_first\"", PIN_INTERACT_CHOICES, "贴图左键交互优先模式", "Pin Interaction Mode", "选字优先（边缘拖拽移动）或整图拖动优先", "Choose text selection first or window drag first", "pin interaction mode"),
    def_toggle!("cap-pin-border", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinShowBorder", "capture.updateSettings", "true", "显示贴图分组流光边框", "Show Pin Group Border", "按所属分组配色在贴图边缘渲染识别边框", "Render subtle color border by pin group", "pin border"),
    def_choice!("cap-pin-bstyle", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Advanced, "capture", "pinBorderStyle", "capture.updateSettings", "\"soft_glow\"", PIN_BORDER_CHOICES, "贴图边框视觉风格", "Pin Border Style", "柔和流光、鲜亮边框或纯立体投影", "Border rendering style", "pin border style"),
    def_choice!("cap-pin-dbl", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinDoubleClickAction", "capture.updateSettings", "\"edit\"", PIN_DBLCLICK_CHOICES, "双击贴图动作", "Double-Click Pin Action", "双击贴图时进入标注编辑、折叠缩略或直接关闭", "Action on double-clicking a pin", "pin double click"),
    def_choice!("cap-pin-mid", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Advanced, "capture", "pinMiddleClickAction", "capture.updateSettings", "\"reset_scale\"", PIN_MIDCLICK_CHOICES, "中键点击贴图动作", "Middle-Click Pin Action", "鼠标中键点击贴图时的快捷动作", "Action on middle-clicking a pin", "pin middle click"),
    def_toggle!("cap-pin-tb-ann", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Advanced, "capture", "pinToolbarShowAnnotate", "capture.updateSettings", "true", "悬停工具栏显示「标注」按钮", "Show Annotate Button", "贴图工具栏直出二次标注入口", "Show annotate button on pin toolbar", "pin toolbar annotate"),
    def_toggle!("cap-pin-tb-ocr", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Advanced, "capture", "pinToolbarShowOcr", "capture.updateSettings", "true", "悬停工具栏显示「OCR 识字」按钮", "Show OCR Button", "贴图工具栏直出全文识别入口", "Show OCR button on pin toolbar", "pin toolbar ocr"),
    def_toggle!("cap-pin-tb-tr", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Advanced, "capture", "pinToolbarShowTranslate", "capture.updateSettings", "true", "悬停工具栏显示「原位翻译」按钮", "Show Translate Button", "贴图工具栏直出译图覆盖入口", "Show translate button on pin toolbar", "pin toolbar translate"),
    def_toggle!("cap-ctx-pin", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Standard, "capture", "contextMenuPinImage", "capture.updateSettings", "false", "资源管理器图片右键「贴到屏幕」", "Explorer Right-Click Pin Image", "在文件管理器右键图片文件即可直接贴图置顶", "Add Pin to Screen to Explorer image menu", "context menu pin"),
    def_choice!("cap-reg-key", "capture", "pin_region", "历史选区轮换", "Region History Cycling", SettingLevel::Advanced, "capture", "regionHistoryKey", "capture.updateSettings", "\"R\"", REGION_KEY_CHOICES, "截图时轮换历史选区按键", "Cycle Saved Regions Key", "截图状态按下此键快速切换历次框选区域", "Key to cycle through saved capture regions", "region history key"),
    def_int!("cap-reg-limit", "capture", "pin_region", "历史选区轮换", "Region History Cycling", SettingLevel::Advanced, "capture", "regionHistoryLimit", "capture.updateSettings", "10", 0, 50, 5, "", "自动记忆历史选区上限", "Max Recent Regions", "设为 0 仅保留手动置顶选区", "Number of recent regions to retain", "region history limit"),

    // Tab 3: recording
    def_action!("rec-act-start", "capture", "recording", "快速开始录屏", "Quick Record", SettingLevel::Essential, "区域录屏", "全屏录屏", false, "一键启动硬件加速屏幕录制", "Start Hardware Recording", "支持区域、窗口或全屏录制，兼容 MP4/GIF 与双路音频", "Launch region or fullscreen recording", "start recording luping"),
    def_hotkey!("rec-hk-main", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Essential, "Record", "区域录屏快捷键", "Record Shortcut", "呼出录屏选区与参数悬浮栏", "Start/stop region screen recording", "record shortcut luping"),
    def_hotkey!("rec-hk-fs", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "Quick Fullscreen Record", "一键全屏速录快捷键", "Quick Fullscreen Record", "无需选区直接录制主屏，再按立即停止保存", "Instant fullscreen recording toggle", "fullscreen record"),
    def_hotkey!("rec-hk-pause", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "Record Pause", "录制暂停/继续快捷键", "Pause / Resume Record", "录屏过程中随时暂停与继续拼接", "Pause or resume active recording", "record pause"),
    def_path!("rec-save-dir", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Essential, "recording", "saveDirectory", "recording.updateSettings", "打开目录", "录屏文件保存目录", "Recording Save Directory", "录像 MP4 / GIF / WebM 文件输出目录", "Output folder for recorded videos", "recording saveDirectory"),
    def_choice!("rec-format", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Essential, "recording", "format", "recording.updateSettings", "\"mp4_h264\"", REC_FORMAT_CHOICES, "录像编码格式", "Video Format", "H.264 兼容性最佳，H.265 体积更小，GIF 适合短演示", "Container and codec format", "recording format mp4 gif webm"),
    def_int!("rec-fps", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "recording", "fps", "recording.updateSettings", "30", 15, 60, 15, "FPS", "目标录制帧率", "Target Frame Rate", "演示推荐 30 FPS，流畅动效推荐 60 FPS", "Video frame rate", "recording fps"),
    def_int!("rec-bitrate", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Advanced, "recording", "bitrate", "recording.updateSettings", "8", 4, 32, 4, "Mbps", "视频编码码率", "Video Bitrate", "高分辨率屏幕建议 8~16 Mbps", "Video encoding bitrate", "recording bitrate"),
    def_int!("rec-countdown", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "recording", "countdownSeconds", "recording.updateSettings", "3", 0, 10, 1, "s", "开录前倒计时", "Countdown Seconds", "0 表示立刻开始录制", "Pre-recording countdown", "countdown"),
    def_toggle!("rec-sys-audio", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Essential, "recording", "captureSystemAudio", "recording.updateSettings", "true", "录制电脑系统声音 (WASAPI Loopback)", "Capture System Audio", "同步录下扬声器播放的声音", "Record desktop system audio", "system audio"),
    def_toggle!("rec-mic-audio", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Essential, "recording", "captureMicrophone", "recording.updateSettings", "false", "录制麦克风人声", "Capture Microphone", "同步录下麦克风讲解人声", "Record microphone input", "microphone audio"),
    def_toggle!("rec-voice-enh", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Advanced, "recording", "voiceEnhance", "recording.updateSettings", "true", "麦克风人声降噪增强", "Microphone Voice Enhancement", "抑制底噪与风扇环境音", "Suppress background noise", "voice enhance"),
    def_toggle!("rec-cursor", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Standard, "recording", "includeCursor", "recording.updateSettings", "true", "录屏包含鼠标指针", "Include Cursor", "在录像中显示鼠标指针", "Show mouse cursor in video", "recording cursor"),
    def_toggle!("rec-clicks", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Standard, "recording", "showClickEffects", "recording.updateSettings", "true", "录制鼠标点击波纹高亮", "Show Click Effects", "讲解操作时突出展示每次点击位置", "Highlight mouse clicks in video", "recording clicks"),
    def_toggle!("rec-keycast", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Standard, "recording", "includeKeycast", "recording.updateSettings", "false", "录制时自动联动开启按键回显", "Auto-Enable Keycast", "开录自动展示快捷键 HUD，停录自动恢复", "Automatically show Keycast during recording", "recording keycast"),
    def_toggle!("rec-hide-ind", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Advanced, "recording", "hideIndicatorInCapture", "recording.updateSettings", "true", "录屏画面自动隐身控制浮条", "Hide Indicator From Video", "录屏计时悬浮条仅你自己可见，不进入最终视频", "Exclude recording toolbar from video", "hide indicator"),
    def_toggle!("rec-hide-desk", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Advanced, "recording", "hideDesktopIcons", "recording.updateSettings", "false", "录屏期间临时隐藏桌面图标", "Hide Desktop Icons", "呈现纯净演示桌面，停录自动还原", "Hide desktop icons while recording", "hide desktop icons"),
    def_toggle!("rec-hide-tb", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Advanced, "recording", "hideTaskbar", "recording.updateSettings", "false", "录屏期间临时隐藏任务栏", "Hide Taskbar", "避免暴露无关窗口标题，停录自动还原", "Hide taskbar while recording", "hide taskbar"),

    // Tab 4: studio
    def_toggle!("stu-mode", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Standard, "recording", "studioMode", "recording.updateSettings", "false", "启用演播室模式 (Studio Mode)", "Enable Studio Mode", "录制结束后进入美化画布、智能运镜与品牌水印工作流", "Enable auto-zoom, smooth cursor & canvas framing", "studio mode zoom"),
    def_toggle!("stu-zoom", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Standard, "recording", "studioAutoZoom", "recording.updateSettings", "true", "鼠标点击自动平滑推近镜头", "Auto-Zoom on Clicks", "根据操作焦点智能推近与拉远镜头", "Automatically zoom smoothly around clicks", "studio auto zoom"),
    def_choice!("stu-zmode", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Advanced, "recording", "studioZoomMode", "recording.updateSettings", "\"2d\"", STUDIO_ZOOM_MODE_CHOICES, "自动运镜模式", "Zoom Mode", "经典 2D 平滑缩放或 3D 透视景深", "2D or 3D perspective zoom", "studio zoom mode"),
    def_choice!("stu-zpreset", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Advanced, "recording", "studioZoomPreset", "recording.updateSettings", "\"balanced\"", STUDIO_PRESET_CHOICES, "运镜节奏预设", "Zoom Rhythm Preset", "控制镜头倍率、推拉速度与停留时长", "Zoom speed and magnification preset", "studio preset"),
    def_toggle!("stu-smooth", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Advanced, "recording", "studioSmoothCursor", "recording.updateSettings", "true", "丝滑防抖光标轨迹重绘", "Smooth Cursor Motion", "消除鼠标移动抖动，呈现电影级顺滑光标", "Smooth out cursor jitter", "smooth cursor"),
    def_toggle!("stu-frame", "capture", "studio", "演播室与自动电影运镜", "Studio & Auto Cinema Zoom", SettingLevel::Advanced, "recording", "studioAutoFrame", "recording.updateSettings", "true", "自动圆角渐变画布包装", "Auto Canvas Framing", "为录屏自动套用高质感圆角与背景阴影", "Wrap recording in studio frame", "auto frame"),
    def_toggle!("stu-wm-cap", "capture", "studio", "企业溯源与品牌水印", "Watermark Policy", SettingLevel::Standard, "capture", "watermarkEnabled", "capture.updateSettings", "false", "启用截图水印", "Enable Screenshot Watermark", "在保存或复制的截图中嵌入品牌文字或平铺溯源水印", "Apply watermark to screenshots", "watermark capture shuiyin"),
    def_choice!("stu-wm-mode", "capture", "studio", "企业溯源与品牌水印", "Watermark Policy", SettingLevel::Advanced, "capture", "watermarkMode", "capture.updateSettings", "\"corner_text\"", WATERMARK_MODE_CHOICES, "截图水印形态", "Watermark Mode", "全图平铺、角落文字或图片徽标", "Tiled, corner text, or logo image", "watermark mode"),
    def_text!("stu-wm-text", "capture", "studio", "企业溯源与品牌水印", "Watermark Policy", SettingLevel::Advanced, "capture", "watermarkText", "capture.updateSettings", "\"Tools3000\"", "水印文字模板", "Watermark Text Template", "支持动态变量：{user} {host} {ip} {date} {time}", "Supports {user} {host} {ip} {date} {time}", "watermark text template"),
    def_int!("stu-wm-opa", "capture", "studio", "企业溯源与品牌水印", "Watermark Policy", SettingLevel::Advanced, "capture", "watermarkOpacity", "capture.updateSettings", "28", 8, 100, 4, "%", "水印不透明度", "Watermark Opacity", "调节水印醒目程度（建议 16%~36%）", "Watermark opacity percent", "watermark opacity"),
    def_toggle!("stu-wm-rec", "capture", "studio", "企业溯源与品牌水印", "Watermark Policy", SettingLevel::Advanced, "recording", "studioWatermarkEnabled", "recording.updateSettings", "false", "启用演播室视频水印", "Enable Video Watermark", "为录制的演播室视频叠加品牌水印", "Apply watermark to studio recordings", "studio watermark"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 文本识别与翻译 (ocr) — 3 页签全量真实 RPC (ocr.* + translate.*)
    // ═══════════════════════════════════════════════════════════════════════════
    def_hotkey!("ocr-hk-main", "ocr", "recognize", "文字识别 (OCR) 核心设置", "OCR Core Settings", SettingLevel::Essential, "OCR", "截屏文字识别快捷键", "OCR Capture Shortcut", "框选屏幕任意区域毫秒识别中英文、代码与表格", "Capture screen area for instant OCR", "ocr shortcut shibie"),
    def_choice!("ocr-engine", "ocr", "recognize", "文字识别 (OCR) 核心设置", "OCR Core Settings", SettingLevel::Essential, "ocr", "engine", "ocr.updateSettings", "\"auto\"", OCR_ENGINE_CHOICES, "OCR 识别引擎", "OCR Engine", "自动优先使用离线高精度 PP-OCRv6，未下载时自动降级系统 OCR", "Prefer offline PP-OCRv6 with Windows OCR fallback", "ocr engine ppocr windows"),
    def_choice!("ocr-pres", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Standard, "ocr", "capturePresentation", "ocr.updateSettings", "\"workbench\"", OCR_PRES_CHOICES, "识别结果展示形态", "OCR Result Presentation", "选择工作台窗口、轻悬浮窗、贴图选字或静默直写剪贴板", "How OCR results are displayed", "ocr presentation workbench silent"),
    def_toggle!("ocr-copy", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Essential, "ocr", "copyResult", "ocr.updateSettings", "true", "识别完成后自动复制全文", "Auto-Copy OCR Result", "识别结果立刻写入系统剪贴板随时粘贴", "Automatically copy recognized text", "ocr copy result"),
    def_toggle!("ocr-livetext", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Standard, "ocr", "liveTextOnPin", "ocr.updateSettings", "true", "贴图支持原位划词选字", "Live Text on Pins", "贴图后无需二次操作即可直接划选图片内文字", "Select text directly on pinned images", "liveText pin"),

    def_hotkey!("tr-hk-quick", "ocr", "translate", "划词与截屏翻译", "Selection & Capture Translate", SettingLevel::Essential, "Quick Translate", "划词 / 剪贴板翻译快捷键", "Quick Translate Shortcut", "选中任意文字一键呼出译文或触发静默原位替换", "Translate selected text or clipboard", "translate shortcut fanyi"),
    def_choice!("tr-target", "ocr", "translate", "互译目标语言", "Translation Languages", SettingLevel::Essential, "translate", "targetLang", "translate.updateSettings", "\"zh-CN\"", TR_LANG_CHOICES, "第一目标语言", "Primary Target Language", "外语内容默认翻译为此语言", "Default target language", "target language"),
    def_choice!("tr-secondary", "ocr", "translate", "互译目标语言", "Translation Languages", SettingLevel::Standard, "translate", "secondaryTargetLang", "translate.updateSettings", "\"en\"", TR_LANG_CHOICES, "反向互译第二语言", "Secondary Target Language", "当原文已是第一语言时自动互译为此语言", "Reverse target language when source matches primary", "secondary language"),
    def_choice!("tr-pres", "ocr", "translate", "互译目标语言", "Translation Languages", SettingLevel::Standard, "translate", "capturePresentation", "translate.updateSettings", "\"ephemeral\"", TR_PRES_CHOICES, "截屏翻译展示形态", "Capture Translation Mode", "悬浮译文窗、对照工作台或贴图原位译图覆盖", "Presentation mode for screenshot translation", "translate presentation"),
    def_int!("tr-timeout", "ocr", "translate", "互译目标语言", "Translation Languages", SettingLevel::Advanced, "translate", "timeoutSec", "translate.updateSettings", "15", 3, 60, 3, "s", "网络请求超时时间", "Request Timeout", "使用自定义 API 或本地大模型时可适当调大", "Translation HTTP timeout", "translate timeout"),

    def_choice!("ocr-tier", "ocr", "models", "模型精度档位", "Model Accuracy Tier", SettingLevel::Standard, "ocr", "modelTier", "ocr.updateSettings", "\"mobile\"", OCR_TIER_CHOICES, "PP-OCR 推理精度档位", "PP-OCR Accuracy Tier", "Mobile 轻量极速；Server 精修版对复杂排版与小字更准", "Choose Mobile fast or Server high-accuracy", "ocr tier mobile server"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 历史剪贴板 (clipboard) — 完整 6 组真实 RPC (clipboard.updateSettings)
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("clip-enabled", "clipboard", "", "持久化剪贴板历史", "Clipboard History", SettingLevel::Essential, "clipboard", "enabled", "clipboard.updateSettings", "true", "启用历史剪贴板监听", "Enable Clipboard History", "后台自动记录文本、图片与文件路径至 SQLite WAL 数据库", "Record text, images & files to Rust SQLite WAL", "clipboard enable jiantieban"),
    def_hotkey!("clip-hk-main", "clipboard", "", "持久化剪贴板历史", "Clipboard History", SettingLevel::Essential, "Toggle Clipboard", "呼出历史剪贴板快捷键", "Open Clipboard Shortcut", "支持绑定 Win+V 直接接管系统剪贴板", "Open clipboard history (supports Win+V)", "clipboard hotkey alt+v win+v"),

    def_hotkey!("clip-hk-qpaste", "clipboard", "", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Standard, "Paste Queue Next", "顺序粘贴队列下一项", "Paste Queue Next", "按入队顺序依次粘贴多条记录（填表神器）", "Paste next queued item in order", "paste queue next alt+q"),
    def_hotkey!("clip-hk-qrec", "clipboard", "", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Standard, "Paste Queue Record", "开启/停止队列连续录制", "Toggle Queue Recording", "录制态下每次 Ctrl+C 自动按顺序入队", "Record consecutive copies into queue", "paste queue record"),
    def_hotkey!("clip-hk-qfill", "clipboard", "", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Advanced, "Paste Queue Auto Fill", "一键 Tab 连续自动填表", "Auto-Fill with Tab", "自动执行「粘贴 -> Tab -> 粘贴下一项」填完表单", "Auto paste + Tab across form fields", "paste queue autofill"),
    def_toggle!("clip-q-hijack", "clipboard", "", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Standard, "clipboard", "pasteQueueHijackCtrlV", "clipboard.updateSettings", "false", "队列激活时自动接管 Ctrl+V", "Hijack Ctrl+V While Queue Active", "直接连按 Ctrl+V 即可顺序吐出队列内容", "Press Ctrl+V repeatedly to paste queue items", "paste queue ctrl+v"),
    def_toggle!("clip-q-overlay", "clipboard", "", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Standard, "clipboard", "pasteQueueShowOverlay", "clipboard.updateSettings", "true", "显示悬浮队列进度胶囊", "Show Queue Progress Capsule", "在屏幕边缘温和提示当前剩余队列条数与下一项", "Show floating queue status badge", "paste queue overlay"),
    def_int!("clip-q-delay", "clipboard", "", "粘贴队列（顺序接力粘贴）", "Paste Queue", SettingLevel::Advanced, "clipboard", "pasteQueueTabDelayMs", "clipboard.updateSettings", "80", 25, 500, 25, "ms", "自动填表 Tab 切换间隔", "Auto-Fill Tab Delay", "适配响应较慢的网页表单或 ERP 系统", "Delay between Tab keystrokes", "paste queue delay"),

    def_toggle!("clip-autopaste", "clipboard", "", "粘贴与捕获行为", "Paste & Capture Behavior", SettingLevel::Essential, "clipboard", "autoPaste", "clipboard.updateSettings", "true", "选中条目后自动发送粘贴 (Ctrl+V)", "Auto-Paste on Select", "关闭则仅写入系统剪贴板不自动粘贴", "Automatically paste into target app", "autoPaste"),
    def_toggle!("clip-plain", "clipboard", "", "粘贴与捕获行为", "Paste & Capture Behavior", SettingLevel::Standard, "clipboard", "plainTextByDefault", "clipboard.updateSettings", "false", "默认以纯文本格式粘贴", "Plain Text by Default", "自动剥离富文本字体颜色与排版格式", "Strip rich formatting by default", "plainText"),
    def_toggle!("clip-hide-blur", "clipboard", "", "粘贴与捕获行为", "Paste & Capture Behavior", SettingLevel::Essential, "clipboard", "hideOnBlur", "clipboard.updateSettings", "true", "点击窗口外部自动隐藏", "Auto-Hide on Blur", "未置顶时点击其他窗口即收起面板", "Hide popup when clicking outside", "hideOnBlur"),
    def_toggle!("clip-hide-paste", "clipboard", "", "粘贴与捕获行为", "Paste & Capture Behavior", SettingLevel::Essential, "clipboard", "hideOnPaste", "clipboard.updateSettings", "true", "粘贴完成后自动关闭面板", "Hide After Paste", "连续批量粘贴时可关闭此项", "Dismiss popup after pasting", "hideOnPaste"),
    def_toggle!("clip-single-click", "clipboard", "", "粘贴与捕获行为", "Paste & Capture Behavior", SettingLevel::Standard, "clipboard", "singleClickPaste", "clipboard.updateSettings", "false", "单击条目直接粘贴（免双击）", "Single-Click to Paste", "开启后鼠标单击列表条目即刻粘贴", "Paste immediately on single click", "singleClickPaste"),
    def_toggle!("clip-focus-search", "clipboard", "", "粘贴与捕获行为", "Paste & Capture Behavior", SettingLevel::Standard, "clipboard", "autoFocusSearchOnShow", "clipboard.updateSettings", "false", "呼出时自动聚焦顶部搜索框", "Auto-Focus Search on Open", "打开面板瞬间直接打字筛选（100% 兼容中文输入法）", "Focus search input on open", "autoFocusSearchOnShow"),
    def_toggle!("clip-cap-img", "clipboard", "", "粘贴与捕获行为", "Paste & Capture Behavior", SettingLevel::Standard, "clipboard", "captureImages", "clipboard.updateSettings", "true", "捕获并缩略保存剪贴板图片", "Capture Images", "支持图片快速预览与一键贴图", "Save copied images into history", "captureImages"),
    def_int!("clip-max-img", "clipboard", "", "粘贴与捕获行为", "Paste & Capture Behavior", SettingLevel::Advanced, "clipboard", "maxImageMb", "clipboard.updateSettings", "16", 1, 64, 4, "MB", "单张图片捕获体积上限", "Max Image Size", "超过上限的超大图将跳过落盘以保护磁盘空间", "Skip images larger than limit", "maxImageMb"),
    def_toggle!("clip-cap-files", "clipboard", "", "粘贴与捕获行为", "Paste & Capture Behavior", SettingLevel::Standard, "clipboard", "captureFiles", "clipboard.updateSettings", "true", "捕获复制的文件路径列表", "Capture Copied Files", "记录从文件管理器 Ctrl+C 的文件列表", "Track copied file paths", "captureFiles"),
    def_choice!("clip-density", "clipboard", "", "粘贴与捕获行为", "Paste & Capture Behavior", SettingLevel::Standard, "clipboard", "listDensity", "clipboard.updateSettings", "\"standard\"", CLIP_DENSITY_CHOICES, "列表排版密度", "List Density", "紧凑模式同屏展示更多条目，宽松模式更易浏览", "Adjust row padding density", "listDensity"),

    def_choice!("clip-pos-mode", "clipboard", "", "窗口定位与保留策略", "Placement & Retention", SettingLevel::Standard, "clipboard", "windowPositionMode", "clipboard.updateSettings", "\"follow_mouse\"", CLIP_POS_CHOICES, "窗口弹出位置策略", "Window Placement Mode", "跟随光标弹出、记住上次拖拽位置或固定绝对坐标", "Where clipboard window appears", "windowPositionMode"),
    def_toggle!("clip-lock-bounds", "clipboard", "", "窗口定位与保留策略", "Placement & Retention", SettingLevel::Advanced, "clipboard", "lockWindowBounds", "clipboard.updateSettings", "false", "锁定窗口位置与尺寸", "Lock Window Bounds", "防止无意拖歪或改变固定窗口大小", "Prevent accidental move/resize", "lockWindowBounds"),
    def_int!("clip-max-items", "clipboard", "", "窗口定位与保留策略", "Placement & Retention", SettingLevel::Essential, "clipboard", "maxItems", "clipboard.updateSettings", "5000", 100, 5000, 100, "", "历史记录保留最大条数", "Max History Items", "纯 Rust SQLite WAL 引擎默认 5000 条丝滑零卡顿", "Maximum non-pinned items retained", "maxItems 5000"),
    def_int!("clip-max-days", "clipboard", "", "窗口定位与保留策略", "Placement & Retention", SettingLevel::Standard, "clipboard", "maxDays", "clipboard.updateSettings", "0", 0, 3650, 30, "d", "自动过期天数（0 为永久）", "Retention Days (0=Forever)", "超期未置顶记录将自动清理", "Auto-expire items older than N days", "maxDays"),
    def_text!("clip-excl-apps", "clipboard", "", "隐私安全防护", "Privacy Guard", SettingLevel::Standard, "clipboard", "excludedApps", "clipboard.updateSettings", "\"\"", "排除监听进程列表（逗号分隔）", "Excluded Apps (Comma-Separated)", "内置已自动避让 1Password / Bitwarden / KeePass 等敏感密码管理器", "Process names ignored by clipboard monitor", "excludedApps password privacy"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 5. 鼠标手势 (gesture) — 3 页签全量真实 RPC (gesture.updateSettings)
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("gst-bypass-fs", "gesture", "rules", "全局触发与兼容护栏", "Global Trigger & Guards", SettingLevel::Standard, "gesture", "autoBypassFullscreen", "gesture.updateSettings", "true", "全屏应用自动避让手势", "Auto-Bypass Fullscreen", "游戏与全屏视频中自动放行原始鼠标操作", "Disable gestures in fullscreen apps", "gesture fullscreen"),
    def_toggle!("gst-pro-cad", "gesture", "rules", "全局触发与兼容护栏", "Global Trigger & Guards", SettingLevel::Essential, "gesture", "autoBypassProRightClickApps", "gesture.updateSettings", "true", "CAD / 3D 专业软件自动让位右键", "Auto-Bypass CAD/3D Right-Click", "在 AutoCAD / SolidWorks / Blender / KiCad 等中自动放行原生右键视角旋转", "Yield right-click orbit in pro CAD/3D apps", "cad 3d blender solidworks"),
    def_toggle!("gst-loop-vd", "gesture", "rules", "全局触发与兼容护栏", "Global Trigger & Guards", SettingLevel::Advanced, "gesture", "loopVirtualDesktop", "gesture.updateSettings", "true", "切换虚拟桌面首尾循环", "Loop Virtual Desktops", "切到最后一个桌面继续右切时自动回到第一个", "Wrap around virtual desktop switching", "virtual desktop loop"),
    def_choice!("gst-injected", "gesture", "rules", "全局触发与兼容护栏", "Global Trigger & Guards", SettingLevel::Advanced, "gesture", "injectedMousePolicy", "gesture.updateSettings", "\"auto\"", INJECTED_MOUSE_CHOICES, "虚拟机 / 远控鼠标事件策略", "VM / RDP Injected Mouse Policy", "自动兼容 VMware/VirtualBox/Hyper-V/RDP 虚拟光标同时防自环", "Handle injected pointer events in VMs & RDP", "vm vmware rdp injectedMousePolicy"),
    def_hotkey!("gst-hk-pause", "gesture", "rules", "全局触发与兼容护栏", "Global Trigger & Guards", SettingLevel::Standard, "Pause Gestures", "暂停 / 恢复手势快捷键", "Pause Gestures Shortcut", "临时暂停鼠标手势，再按恢复", "Temporarily pause mouse gestures", "pause gesture hotkey"),
    def_choice!("gst-web-eng", "gesture", "rules", "网页搜索动作", "Web Search Action", SettingLevel::Advanced, "gesture", "webSearchEngine", "gesture.updateSettings", "\"bing\"", WEB_SEARCH_CHOICES, "手势「网页搜索选中文字」默认引擎", "Default Web Search Engine", "触发内置网页搜索动作时打开的搜索引擎", "Search engine used by Web Search command", "web search bing google baidu"),

    def_toggle!("gst-trail-vis", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Essential, "gesture", "trailVisible", "gesture.updateSettings", "true", "绘制手势轨迹线条", "Show Gesture Trail", "拖动鼠标时在屏幕上实时渲染平滑抗锯齿霓虹轨迹", "Render smooth anti-aliased gesture stroke", "trailVisible"),
    def_color!("gst-trail-col", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Standard, "gesture", "trailColor", "gesture.updateSettings", "\"#3B82F6\"", "自定义轨迹颜色", "Trail Color", "选择轨迹主色调（支持一键色盘或 HEX）", "Custom gesture trail color", "trailColor"),
    def_int!("gst-trail-w", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Standard, "gesture", "trailWidth", "gesture.updateSettings", "4", 2, 10, 1, "px", "轨迹线条粗细", "Trail Width", "控制轨迹线条的物理宽度", "Stroke thickness", "trailWidth"),
    def_toggle!("gst-hint", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Essential, "gesture", "showActionHint", "gesture.updateSettings", "true", "实时显示当前识别动作浮标", "Show Live Action HUD", "划动过程中实时预览即将执行的动作名称", "Show matched action label while gesturing", "showActionHint"),
    def_toggle!("gst-vol-snd", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Advanced, "gesture", "volumeFeedbackSound", "gesture.updateSettings", "false", "边缘滚轮调音量提示音", "Volume Feedback Sound", "使用屏幕边缘滚轮调节系统音量时播放轻柔提示音", "Play sound when adjusting volume via edge wheel", "volume sound"),
    def_toggle!("gst-fade", "gesture", "appearance", "轨迹视觉外观与反馈", "Trail Appearance & Feedback", SettingLevel::Advanced, "gesture", "trailFadeEnabled", "gesture.updateSettings", "true", "松键后轨迹渐隐消散动效", "Trail Fade-Out Effect", "释放鼠标键后轨迹平滑淡出", "Smoothly fade stroke on release", "trailFadeEnabled"),

    def_toggle!("gst-scribble", "gesture", "algorithm", "防误触与中途反悔机制", "Anti-Mistouch & Cancel", SettingLevel::Standard, "gesture", "enableScribbleCancel", "gesture.updateSettings", "true", "乱画来回涂抹立即取消手势", "Scribble to Cancel", "划错方向时来回晃动鼠标即刻作废本次手势", "Cancel gesture by scribbling back and forth", "scribble cancel"),
    def_toggle!("gst-pause-cancel", "gesture", "algorithm", "防误触与中途反悔机制", "Anti-Mistouch & Cancel", SettingLevel::Standard, "gesture", "pauseCancelEnabled", "gesture.updateSettings", "true", "停顿静止超时自动取消", "Pause-to-Cancel", "按住不动超过阈值即自动放弃本次手势", "Cancel gesture if cursor stays still", "pause cancel"),
    def_int!("gst-pause-ms", "gesture", "algorithm", "防误触与中途反悔机制", "Anti-Mistouch & Cancel", SettingLevel::Advanced, "gesture", "pauseCancelMs", "gesture.updateSettings", "900", 400, 2000, 100, "ms", "静止反悔超时阈值", "Pause Cancel Threshold", "停顿超过该毫秒数自动取消", "Milliseconds before pause cancel", "pauseCancelMs"),
    def_choice!("gst-target-mode", "gesture", "algorithm", "几何识别引擎参数", "Recognition Engine", SettingLevel::Advanced, "gesture", "targetMode", "gesture.updateSettings", "\"underPointer\"", GESTURE_TARGET_CHOICES, "手势目标窗口判定模式", "Target Window Mode", "以光标下方窗口为准或以当前焦点窗口为准", "Target window under cursor or foreground", "targetMode"),
    def_int!("gst-min-seg", "gesture", "algorithm", "几何识别引擎参数", "Recognition Engine", SettingLevel::Advanced, "gesture", "minSegmentDistance", "gesture.updateSettings", "24", 12, 48, 4, "px", "最小有效识别距离", "Minimum Segment Distance", "移动低于此像素值不视为有效手势（防点击抖动误触）", "Minimum drag distance to register stroke", "minSegmentDistance"),
    def_int!("gst-threshold", "gesture", "algorithm", "几何识别引擎参数", "Recognition Engine", SettingLevel::Advanced, "gesture", "shapeMatchThreshold", "gesture.updateSettings", "75", 55, 100, 5, "%", "轨迹形状匹配严格度", "Shape Match Strictness", "数值越高要求划动越标准", "Gesture matching strictness", "shapeMatchThreshold"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 6. 屏幕触发角 (hotcorner) — hotcorner.updateSettings
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("hc-enabled", "hotcorner", "", "触发角总控与避让", "Hot Corners Control", SettingLevel::Essential, "hotcorner", "enabled", "hotcorner.updateSettings", "false", "启用屏幕四角触发", "Enable Hot Corners", "光标轻推屏幕四角毫秒级呼出高频功能", "Trigger actions by pushing cursor into screen corners", "hotcorner enable chufajiao"),
    def_toggle!("hc-bypass-fs", "hotcorner", "", "触发角总控与避让", "Hot Corners Control", SettingLevel::Standard, "hotcorner", "autoBypassFullscreen", "hotcorner.updateSettings", "true", "全屏应用自动避让", "Auto-Bypass Fullscreen", "玩全屏游戏或观影时自动静默屏幕四角", "Pause corners in fullscreen apps", "hotcorner fullscreen"),
    def_choice!("hc-tl", "hotcorner", "", "屏幕四角动作绑定", "Corner Actions", SettingLevel::Essential, "hotcorner", "corners.topLeft.action", "hotcorner.updateSettings", "\"none\"", HOTCORNER_ACTION_CHOICES, "左上角动作", "Top-Left Corner", "光标移入屏幕左上角时执行的功能", "Action for top-left corner", "hotcorner top left"),
    def_choice!("hc-tr", "hotcorner", "", "屏幕四角动作绑定", "Corner Actions", SettingLevel::Essential, "hotcorner", "corners.topRight.action", "hotcorner.updateSettings", "\"none\"", HOTCORNER_ACTION_CHOICES, "右上角动作", "Top-Right Corner", "光标移入屏幕右上角时执行的功能", "Action for top-right corner", "hotcorner top right"),
    def_choice!("hc-bl", "hotcorner", "", "屏幕四角动作绑定", "Corner Actions", SettingLevel::Essential, "hotcorner", "corners.bottomLeft.action", "hotcorner.updateSettings", "\"none\"", HOTCORNER_ACTION_CHOICES, "左下角动作", "Bottom-Left Corner", "光标移入屏幕左下角时执行的功能", "Action for bottom-left corner", "hotcorner bottom left"),
    def_choice!("hc-br", "hotcorner", "", "屏幕四角动作绑定", "Corner Actions", SettingLevel::Essential, "hotcorner", "corners.bottomRight.action", "hotcorner.updateSettings", "\"none\"", HOTCORNER_ACTION_CHOICES, "右下角动作", "Bottom-Right Corner", "光标移入屏幕右下角时执行的功能", "Action for bottom-right corner", "hotcorner bottom right"),
    def_int!("hc-delay", "hotcorner", "", "触发时机", "Trigger Timing", SettingLevel::Standard, "hotcorner", "delay", "hotcorner.updateSettings", "250", 100, 1000, 50, "ms", "角落停留触发延迟", "Corner Dwell Delay", "调大可减少滑过屏幕边缘时的意外误触", "Hold time before corner triggers", "hotcorner delay"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 7. 快捷短语 (text_expander) — textExpander.updateSettings
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("te-enabled", "text_expander", "", "短语引擎与隐私守卫", "Engine & Privacy Guard", SettingLevel::Essential, "text_expander", "enabled", "textExpander.updateSettings", "true", "启用快捷短语自动展开", "Enable Text Expander", "输入预设缩写自动替换为完整正文或动态时间/剪贴板宏", "Expand typed abbreviations into templates", "textExpander enable duanyu"),
    def_toggle!("te-auto-excl", "text_expander", "", "短语引擎与隐私守卫", "Engine & Privacy Guard", SettingLevel::Essential, "text_expander", "autoExcludeSensitiveApps", "textExpander.updateSettings", "true", "自动避让密码管理器与安全终端", "Auto-Exclude Password Managers", "在 KeePass / 1Password / Bitwarden / 银行密码框内自动静默", "Automatically pause inside password managers", "autoExcludeSensitiveApps password"),
    def_toggle!("te-restore-clip", "text_expander", "", "短语引擎与隐私守卫", "Engine & Privacy Guard", SettingLevel::Standard, "text_expander", "restoreClipboard", "textExpander.updateSettings", "true", "展开长短语后静默恢复原剪贴板", "Restore Clipboard After Expand", "140ms 后自动还原用户原有剪贴板内容，零污染", "Silently restore previous clipboard", "restoreClipboard"),
    def_text!("te-excl-procs", "text_expander", "", "短语引擎与隐私守卫", "Engine & Privacy Guard", SettingLevel::Advanced, "text_expander", "excludedProcesses", "textExpander.updateSettings", "\"\"", "自定义排除进程（逗号分隔）", "Custom Excluded Processes", "在这些进程内禁用短语展开（如 cmd.exe, mstsc.exe）", "Processes excluded from snippet expansion", "excludedProcesses"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 8. 窗口管理 (window_manager) — 4 页签全量真实 RPC (windowManager.updateSettings)
    // ═══════════════════════════════════════════════════════════════════════════
    // Tab 1: snap_zones
    def_toggle!("wm-snap-en", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Essential, "window_manager", "snapZones.enabled", "windowManager.updateSettings", "true", "启用 SnapZones 磁吸分屏", "Enable SnapZones", "拖窗即可按自定义网格或画布分区丝滑吸附", "Snap windows into custom layouts on drag", "snapZones enable fenping"),
    def_choice!("wm-snap-trig", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Essential, "window_manager", "snapZones.triggerMode", "windowManager.updateSettings", "\"shift\"", SNAP_TRIGGER_CHOICES, "拖窗激活磁吸方式", "Snap Trigger Mode", "按住 Shift、拖窗点右键或贴边自动激活分屏叠层", "How drag-to-snap overlay activates", "snap trigger shift"),
    def_toggle!("wm-snap-span", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Standard, "window_manager", "snapZones.spanMultipleZones", "windowManager.updateSettings", "true", "允许单窗口跨多个相邻分区合并吸附", "Span Multiple Zones", "拖到分区交界处即可同时占据多个格子", "Allow spanning adjacent zones", "spanMultipleZones"),
    def_int!("wm-snap-gap", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Standard, "window_manager", "snapZones.zoneGap", "windowManager.updateSettings", "8", 0, 48, 2, "px", "相邻分区窗口间距", "Zone Spacing Gap", "分屏窗口之间的美学呼吸留白", "Gap between snapped windows", "zoneGap"),
    def_int!("wm-snap-opa", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Advanced, "window_manager", "snapZones.overlayOpacity", "windowManager.updateSettings", "55", 15, 95, 5, "%", "分屏引导叠层透明度", "Overlay Opacity", "拖拽时半透明分区预览遮罩的不透明度", "Zone overlay opacity", "overlayOpacity"),
    def_toggle!("wm-snap-num", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Standard, "window_manager", "snapZones.showZoneNumbers", "windowManager.updateSettings", "true", "显示分区编号", "Show Zone Numbers", "在每个分屏格子中央醒目标注数字编号", "Display zone numbers on overlay", "showZoneNumbers"),
    def_toggle!("wm-snap-rem", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Advanced, "window_manager", "snapZones.rememberLastZone", "windowManager.updateSettings", "true", "新打开同应用自动归位上次分区", "Remember Last Zone", "自动将重启的应用贴靠回之前的分屏格子", "Move reopened apps to last known zone", "rememberLastZone"),
    def_toggle!("wm-snap-rest", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Advanced, "window_manager", "snapZones.restoreOriginalSize", "windowManager.updateSettings", "true", "拖离分区自动恢复原始窗口尺寸", "Restore Original Size on Unsnap", "把窗口从分屏格子拉出时还原原本宽高", "Restore pre-snap dimensions when dragging away", "restoreOriginalSize"),
    def_toggle!("wm-snap-vd", "window_manager", "snap_zones", "SnapZones 磁吸吸附行为", "SnapZones Behavior", SettingLevel::Advanced, "window_manager", "snapZones.perVirtualDesktop", "windowManager.updateSettings", "false", "按虚拟桌面独立绑定不同分屏布局", "Per-Virtual-Desktop Layouts", "让办公桌面与编码桌面拥有各自专属的分屏结构", "Assign distinct layouts per virtual desktop", "perVirtualDesktop"),

    // Tab 2: workspaces
    def_toggle!("wm-ws-en", "window_manager", "workspaces", "工作区快照配置", "Workspaces Settings", SettingLevel::Essential, "window_manager", "workspaces.enabled", "windowManager.updateSettings", "true", "启用 Workspaces 一键工作区", "Enable Workspaces", "一键启动整组项目应用并自动摆放到指定屏幕与分屏位", "Launch and arrange app groups in one click", "workspaces enable gongzuoqu"),
    def_hotkey!("wm-hk-ws-hub", "window_manager", "workspaces", "工作区快照配置", "Workspaces Settings", SettingLevel::Essential, "Open Workspace Hub", "呼出工作区快捷中枢快捷键", "Workspace Hub Shortcut", "随时一键切换不同工作场景快照", "Open quick Workspace Hub launcher", "workspace hub hotkey"),
    def_choice!("wm-ws-unm", "window_manager", "workspaces", "工作区快照配置", "Workspaces Settings", SettingLevel::Standard, "window_manager", "workspaces.unmatchedWindowPolicy", "windowManager.updateSettings", "\"keep\"", WS_UNMATCHED_CHOICES, "启动工作区时对无关窗口的处理", "Unmatched Windows Policy", "选择保留原状、最小化或静默收纳到托盘", "How to handle apps not in the launched workspace", "unmatched policy"),

    // Tab 3: quick_switch
    def_toggle!("wm-qs-en", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Essential, "window_manager", "quickSwitch.enabled", "windowManager.updateSettings", "true", "启用 Quick Switch 窗口速切", "Enable Quick Switch", "支持拼音搜窗、数字 1-9 直达与 60FPS DWM 实景预览", "Pinyin window filter, 1-9 jump & live DWM preview", "quickSwitch alttab"),
    def_toggle!("wm-qs-alttab", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Essential, "window_manager", "quickSwitch.replaceAltTab", "windowManager.updateSettings", "true", "接管系统 Alt+Tab 切窗体验", "Replace System Alt+Tab", "用更清晰高效的纯原生切窗面板取代默认 Alt+Tab", "Use Quick Switch for Alt+Tab", "replaceAltTab"),
    def_toggle!("wm-qs-same", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Standard, "window_manager", "quickSwitch.sameAppEnabled", "windowManager.updateSettings", "true", "启用同应用窗口速切 (Alt+`)", "Same-App Switch (Alt+`)", "像 macOS Command+` 一样仅在当前软件多窗口间切换", "Cycle windows of current app only", "sameAppEnabled"),
    def_toggle!("wm-qs-prev", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Standard, "window_manager", "quickSwitch.showPreview", "windowManager.updateSettings", "true", "显示右侧 60FPS DWM 实时窗口预览", "Show Live DWM Preview", "悬停或键盘选中即刻呈现真实动态画面", "Live thumbnail preview of hovered window", "showPreview"),
    def_toggle!("wm-qs-pinyin", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Standard, "window_manager", "quickSwitch.enablePinyinSearch", "windowManager.updateSettings", "true", "开启中文拼音与首字母搜窗", "Enable Pinyin Window Search", "切窗面板内直接打拼音首字母秒定位窗口", "Filter open windows via Pinyin", "enablePinyinSearch"),
    def_choice!("wm-qs-dens", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Advanced, "window_manager", "quickSwitch.density", "windowManager.updateSettings", "\"comfortable\"", QS_DENSITY_CHOICES, "切窗列表行高密度", "Switcher Row Density", "紧凑或舒展列表布局", "List row density", "density"),
    def_toggle!("wm-qs-curd", "window_manager", "quick_switch", "Quick Switch 切窗引擎", "Quick Switch Engine", SettingLevel::Advanced, "window_manager", "quickSwitch.currentDesktopOnly", "windowManager.updateSettings", "false", "仅列出当前虚拟桌面窗口", "Current Virtual Desktop Only", "屏蔽其他虚拟桌面的窗口干扰", "Show windows on current desktop only", "currentDesktopOnly"),

    // Tab 4: utilities
    def_toggle!("wm-aot-en", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Essential, "window_manager", "alwaysOnTop.enabled", "windowManager.updateSettings", "true", "启用窗口置顶 (Always on Top)", "Enable Always on Top", "一键将任意窗口钉在最前方并绘制醒目边框", "Pin any window above others", "alwaysOnTop zhiding"),
    def_toggle!("wm-aot-brd", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Standard, "window_manager", "alwaysOnTop.showBorder", "windowManager.updateSettings", "true", "置顶窗口显示彩色识别边框", "Show Pinned Border", "清晰区分当前哪些窗口处于置顶态", "Draw colored border around pinned window", "alwaysOnTop border"),
    def_color!("wm-aot-col", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Advanced, "window_manager", "alwaysOnTop.borderColor", "windowManager.updateSettings", "\"#3B82F6\"", "置顶边框颜色", "Pinned Border Color", "自定义置顶窗口边框颜色", "Color of always-on-top frame", "alwaysOnTop color"),
    def_toggle!("wm-opa-en", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Standard, "window_manager", "opacity.enabled", "windowManager.updateSettings", "true", "启用窗口透明度调节", "Enable Window Opacity", "支持热键或标题栏滚轮微调半透明对比参考", "Adjust window transparency", "opacity touming"),
    def_toggle!("wm-opa-whl", "window_manager", "utilities", "窗口置顶与透明度", "Always on Top & Opacity", SettingLevel::Standard, "window_manager", "opacity.wheelOnTitlebar", "windowManager.updateSettings", "true", "标题栏滚轮直接调节透明度", "Titlebar Scroll Opacity", "光标悬停窗口标题栏滚动滚轮即时调透", "Scroll on titlebar to change opacity", "wheelOnTitlebar"),
    def_toggle!("wm-altdrag-en", "window_manager", "utilities", "任意拖拽与焦点高亮", "Alt-Drag & Focus Border", SettingLevel::Standard, "window_manager", "altDrag.enabled", "windowManager.updateSettings", "true", "启用 Alt+任意位置拖移与缩放窗口", "Enable Alt-Drag Move/Resize", "按住修饰键在窗口任意位置左键拖拽移动、右键拖拽缩放", "Move/resize windows from anywhere", "altDrag"),
    def_choice!("wm-altdrag-mod", "window_manager", "utilities", "任意拖拽与焦点高亮", "Alt-Drag & Focus Border", SettingLevel::Advanced, "window_manager", "altDrag.modifier", "windowManager.updateSettings", "\"alt\"", ALTDRAG_MOD_CHOICES, "任意拖拽触发修饰键", "Alt-Drag Modifier", "若与设计软件 Alt 冲突可切换为 Ctrl+Alt", "Modifier key for Alt-Drag", "altDrag modifier"),
    def_toggle!("wm-focus-en", "window_manager", "utilities", "任意拖拽与焦点高亮", "Alt-Drag & Focus Border", SettingLevel::Standard, "window_manager", "focusBorder.enabled", "windowManager.updateSettings", "false", "启用当前活动窗口焦点高亮边框", "Enable Active Focus Border", "多屏办公时一眼锁定键盘焦点所在窗口", "Highlight active window border", "focusBorder"),
    def_toggle!("wm-mm-center", "window_manager", "utilities", "多屏协同与托盘收纳", "Multi-Monitor & Tray Minimize", SettingLevel::Standard, "window_manager", "multiMonitor.centerNewWindows", "windowManager.updateSettings", "false", "新打开窗口自动居中于鼠标所在屏幕", "Center New Windows on Cursor Monitor", "彻底告别多屏时弹窗跑偏到副屏角落", "Place newly opened windows on active monitor", "centerNewWindows"),
    def_toggle!("wm-mm-tray", "window_manager", "utilities", "多屏协同与托盘收纳", "Multi-Monitor & Tray Minimize", SettingLevel::Standard, "window_manager", "multiMonitor.enableTrayMinimize", "windowManager.updateSettings", "true", "允许将任意窗口收纳至系统托盘", "Enable Minimize to Tray", "给任务栏减负，一键收纳不常用但需保活的窗口", "Minimize any window to system tray", "enableTrayMinimize"),
    def_action!("wm-act-rescue", "window_manager", "utilities", "多屏协同与托盘收纳", "Multi-Monitor & Tray Minimize", SettingLevel::Standard, "救援屏外失踪窗口", "还原全部托盘窗口", false, "一键窗口急救工具", "Window Rescue Tools", "拔掉外接显示器后快速拉回卡在屏外的窗口，或还原全部托盘窗口", "Recover off-screen or tray-minimized windows", "rescue restore tray"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 9. 键盘映射 (keyboard_remapper) — keyboardRemapper.updateSettings
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("rm-enabled", "keyboard_remapper", "", "键盘映射总控与安全护栏", "Remapper Engine & Safety", SettingLevel::Essential, "keyboard_remapper", "enabled", "keyboardRemapper.updateSettings", "false", "启用键盘映射引擎", "Enable Keyboard Remapper", "低级键盘钩子实时重映射单键、组合键与 CapsLock 超键层", "Enable key & shortcut remapping", "keyboardRemapper enable gaijian"),
    def_toggle!("rm-caps-en", "keyboard_remapper", "", "键盘映射总控与安全护栏", "Remapper Engine & Safety", SettingLevel::Essential, "keyboard_remapper", "capsLayer.enabled", "keyboardRemapper.updateSettings", "false", "启用 CapsLock 超键引导层", "Enable CapsLock Super Layer", "短按 CapsLock 照常切大小写，长按+其他键变身双手不离主键区操控层", "Tap CapsLock normally; hold for ergonomic navigation layer", "capsLayer capslock super"),
    def_toggle!("rm-bypass-fs", "keyboard_remapper", "", "键盘映射总控与安全护栏", "Remapper Engine & Safety", SettingLevel::Standard, "keyboard_remapper", "autoBypassFullscreen", "keyboardRemapper.updateSettings", "true", "全屏游戏自动暂停键位映射", "Auto-Bypass Fullscreen Games", "防全屏游戏操作冲突或触发反作弊误报", "Pause remapping in fullscreen games", "remapper fullscreen"),
    def_toggle!("rm-bypass-rem", "keyboard_remapper", "", "键盘映射总控与安全护栏", "Remapper Engine & Safety", SettingLevel::Advanced, "keyboard_remapper", "autoBypassRemote", "keyboardRemapper.updateSettings", "true", "远程桌面窗口自动透传原始按键", "Bypass in Remote Desktop", "避免本地改键与远端电脑双重映射冲突", "Yield raw keys to remote sessions", "remapper remote"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 10. 全局快速搜索 (search) — 4 页签真实 RPC (search.saveSettings)
    // ═══════════════════════════════════════════════════════════════════════════
    def_hotkey!("srch-hk-main", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Essential, "Toggle Search", "全局快速搜索呼出快捷键", "Instant Search Shortcut", "毫秒级搜索全盘文件、应用、书签与文档内容", "Open Instant Search anywhere", "search hotkey alt+space sousuo"),
    def_hotkey!("srch-hk-folder", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "Search Active Folder", "限定当前目录极速搜索快捷键", "Search Active Folder Shortcut", "在资源管理器中一键只搜当前文件夹内部文件", "Search strictly within active Explorer folder", "folder search hotkey"),
    def_toggle!("srch-hide-blur", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Essential, "search", "hideOnBlur", "search.saveSettings", "false", "点击窗外失焦时自动隐藏", "Auto-Hide on Focus Loss", "类似 Listary / uTools，点击外部立即收起", "Hide search window when clicking outside", "search hideOnBlur"),
    def_toggle!("srch-hide-open", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Essential, "search", "hideOnOpen", "search.saveSettings", "false", "回车打开目标文件后自动隐藏", "Hide After Opening Item", "启动程序或打开文档后自动收起搜索框", "Dismiss search after launching result", "search hideOnOpen"),
    def_toggle!("srch-clear-show", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "clearQueryOnShow", "search.saveSettings", "false", "每次呼出清空上次输入关键词", "Clear Query on Open", "关闭则自动全选上次关键词方便接着查或直接覆盖", "Reset search text each time opened", "clearQueryOnShow"),
    def_toggle!("srch-pinyin", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Essential, "search", "pinyinEnabled", "search.saveSettings", "true", "启用中文全拼与首字母检索", "Pinyin & Initials Matching", "输入 jh 或 jihua 毫秒匹配中文文件名", "Match Chinese filenames by Pinyin", "pinyinEnabled"),
    def_toggle!("srch-apps", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "enableAppsAndCommands", "search.saveSettings", "true", "聚合搜索本机应用与系统命令", "Include Apps & Commands", "支持首字母秒搜已安装软件与快捷设置入口", "Include installed apps and commands", "enableAppsAndCommands"),
    def_toggle!("srch-bm", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "includeBookmarks", "search.saveSettings", "true", "聚合搜索浏览器书签", "Include Browser Bookmarks", "支持 Chrome / Edge / Firefox 书签一键直达", "Search browser bookmarks", "includeBookmarks"),
    def_toggle!("srch-path", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Advanced, "search", "matchPath", "search.saveSettings", "false", "默认同时匹配完整父目录路径", "Match Full Path", "关闭则优先精准匹配文件名，结果更干净", "Match directory path in addition to filename", "matchPath"),
    def_toggle!("srch-case", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Advanced, "search", "caseSensitive", "search.saveSettings", "false", "默认区分大小写", "Case Sensitive", "开启后严格区分英文大小写", "Case-sensitive filename matching", "caseSensitive"),
    def_choice!("srch-def-cat", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "defaultCategory", "search.saveSettings", "\"all\"", SEARCH_CAT_CHOICES, "呼出默认搜索分类", "Default Category", "打开搜索窗时默认选中的标签页", "Default tab on open", "defaultCategory"),
    def_choice!("srch-icon", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Advanced, "search", "iconStyle", "search.saveSettings", "\"native\"", SEARCH_ICON_CHOICES, "结果列表图标风格", "Result Icon Style", "使用原生 Shell 缩略图标或极致轻量矢量图标", "Native Shell or vector icons", "iconStyle"),
    def_int!("srch-max", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Advanced, "search", "maxResults", "search.saveSettings", "100", 50, 500, 50, "", "单次展示结果上限", "Max Results", "控制结果列表渲染上限以保持极速流畅", "Max results displayed per query", "maxResults"),

    def_choice!("srch-mem-mode", "search", "integration", "内存策略与外部集成", "Memory Policy & Integration", SettingLevel::Standard, "search", "memoryMode", "search.saveSettings", "\"balanced\"", SEARCH_MEM_CHOICES, "索引服务内存驻留策略", "Index Service Memory Mode", "平衡极速响应与后台物理内存占用", "Service RAM retention profile", "memoryMode"),
    def_int!("srch-trim-min", "search", "integration", "内存策略与外部集成", "Memory Policy & Integration", SettingLevel::Advanced, "search", "idleTrimMinutes", "search.saveSettings", "10", 0, 120, 5, "min", "闲置自动收缩工作集时长", "Idle Trim Minutes", "超过设定分钟无查询后自动向系统归还闲置物理内存", "Trim service RAM after idle minutes", "idleTrimMinutes"),
    def_toggle!("srch-ext-api", "search", "integration", "内存策略与外部集成", "Memory Policy & Integration", SettingLevel::Standard, "search", "externalApiEnabled", "search.saveSettings", "false", "开启外部 CLI 与 MCP AI 工具本地管道", "Enable External CLI / MCP Pipe", "允许 tools3000-cli 与 AI 编程助手毫秒查询本机文件索引", "Expose local secure named pipe for CLI & MCP", "externalApiEnabled cli mcp"),
    def_toggle!("srch-ev-compat", "search", "integration", "内存策略与外部集成", "Memory Policy & Integration", SettingLevel::Advanced, "search", "everythingIpcCompat", "search.saveSettings", "false", "兼容 Everything 1.4 IPC 查询桥", "Everything 1.4 IPC Bridge", "允许依赖 Everything IPC 的第三方工具透明接入 Tools3000 索引", "Respond to legacy Everything 1.4 IPC clients", "everythingIpcCompat"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 11. 对话框助手 (dialog_enhancer) — dialog.updateConfig
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("dlg-per-app", "dialog_enhancer", "", "文件对话框核心增强", "File Dialog Acceleration", SettingLevel::Essential, "dialog", "perAppMemory", "dialog.updateConfig", "true", "分应用自动记忆上次打开/保存目录", "Per-App Path Memory", "不同软件各自记住上次访问的工作目录", "Remember last folder per application", "perAppMemory"),
    def_toggle!("dlg-qswitch", "dialog_enhancer", "", "文件对话框核心增强", "File Dialog Acceleration", SettingLevel::Essential, "dialog", "quickSwitch", "dialog.updateConfig", "true", "对话框中键弹出快捷跳转菜单", "Middle-Click Quick Jump", "在文件框空白处按中键或热键直达收藏夹与打开中的资源管理器目录", "Middle-click inside file dialog to jump fast", "quickSwitch middle click"),
    def_toggle!("dlg-autosw", "dialog_enhancer", "", "文件对话框核心增强", "File Dialog Acceleration", SettingLevel::Standard, "dialog", "autoSwitch", "dialog.updateConfig", "false", "自动跟随当前激活的资源管理器路径", "Auto-Follow Active Explorer", "文件对话框弹出瞬间自动跳转至最近激活的文件夹", "Auto-navigate dialog to active Explorer folder", "autoSwitch follow explorer"),
    def_toggle!("dlg-ribbon", "dialog_enhancer", "", "文件对话框核心增强", "File Dialog Acceleration", SettingLevel::Essential, "dialog", "ribbonEnabled", "dialog.updateConfig", "true", "在对话框边缘挂载快捷收藏导航条 (Ribbon)", "Show Quick Ribbon Bar", "贴边展示常用目录与打开中的文件夹一键直达", "Attach quick-jump ribbon bar to dialogs", "ribbonEnabled"),
    def_choice!("dlg-rib-pos", "dialog_enhancer", "", "文件对话框核心增强", "File Dialog Acceleration", SettingLevel::Advanced, "dialog", "ribbonPosition", "dialog.updateConfig", "\"bottom\"", DIALOG_RIBBON_POS_CHOICES, "导航条停靠位置", "Ribbon Dock Position", "贴在对话框顶部或底部外缘", "Dock ribbon at top or bottom", "ribbonPosition"),
    def_toggle!("dlg-inline", "dialog_enhancer", "", "内嵌即打即搜与系统集成", "Inline Search & System Recent", SettingLevel::Standard, "dialog", "inlineSearchEnabled", "dialog.updateConfig", "true", "对话框内嵌极速路径搜索浮窗", "Inline Path Search", "直接在文件框里打字搜全盘目录毫秒跳转", "Search folders inline inside dialogs", "inlineSearchEnabled"),
    def_toggle!("dlg-type-dlg", "dialog_enhancer", "", "内嵌即打即搜与系统集成", "Inline Search & System Recent", SettingLevel::Advanced, "dialog", "directTypeInDialog", "dialog.updateConfig", "false", "文件对话框空白处直接打字呼出搜索", "Direct Type-to-Search in Dialog", "无需快捷键，直接敲字母即可即搜即跳", "Start typing directly inside file dialogs", "directTypeInDialog"),
    def_toggle!("dlg-type-exp", "dialog_enhancer", "", "内嵌即打即搜与系统集成", "Inline Search & System Recent", SettingLevel::Advanced, "dialog", "directTypeInExplorer", "dialog.updateConfig", "false", "资源管理器内直接打字呼出极速搜索", "Direct Type-to-Search in Explorer", "类似 Listary，在文件管理器直接敲拼音/英文定位文件", "Start typing directly inside Explorer", "directTypeInExplorer"),
    def_toggle!("dlg-sys-rec", "dialog_enhancer", "", "内嵌即打即搜与系统集成", "Inline Search & System Recent", SettingLevel::Standard, "dialog", "includeSystemRecent", "dialog.updateConfig", "true", "「最近」菜单融合 Windows 系统最近位置", "Merge Windows Recent Locations", "合并系统历史打开过的文件夹记录", "Include Windows Recent folders", "includeSystemRecent"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 12. 文件占用解锁 (file_locksmith) — system.updateShellMenuConfig
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("fl-ctx-en", "file_locksmith", "", "资源管理器右键集成", "Explorer Context Menu", SettingLevel::Essential, "file_locksmith", "enabled", "system.updateShellMenuConfig", "false", "在系统右键菜单添加「用 Tools3000 解锁占用」", "Add Explorer Context Menu", "右键任意无法删除/重命名的文件或文件夹一键查杀占用进程", "Add Unlock with Tools3000 to right-click menu", "fileLocksmith context menu jiesuo"),
    def_toggle!("fl-shift", "file_locksmith", "", "资源管理器右键集成", "Explorer Context Menu", SettingLevel::Standard, "file_locksmith", "shiftOnly", "system.updateShellMenuConfig", "true", "仅在按住 Shift 右键时显示（保持右键菜单清爽）", "Show Only on Shift+Right-Click", "减少日常右键菜单项数量，按住 Shift 即现", "Require holding Shift to display menu item", "shiftOnly"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 13. Picasa 看图器 (picasa_viewer) — picasaViewer.updateSettings
    // ═══════════════════════════════════════════════════════════════════════════
    def_choice!("pic-zoom", "picasa_viewer", "", "看图器默认打开行为", "Viewer Behavior", SettingLevel::Essential, "picasa", "defaultZoomMode", "picasaViewer.updateSettings", "\"fit\"", PICASA_ZOOM_CHOICES, "图片打开默认缩放模式", "Default Zoom Mode", "自适应屏幕尺寸或 100% 原始像素查看", "Initial zoom level on open", "picasa zoom fit actual"),
    def_choice!("pic-win", "picasa_viewer", "", "看图器默认打开行为", "Viewer Behavior", SettingLevel::Essential, "picasa", "defaultWindowMode", "picasaViewer.updateSettings", "\"floating\"", PICASA_WIN_CHOICES, "默认启动窗口形态", "Default Window Mode", "经典无边框浮动看图或全屏沉浸浏览", "Floating overlay or fullscreen", "picasa window mode"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 14. 按键回显 (keycast) — keycast.updateSettings
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("kc-enabled", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Essential, "keycast", "enabled", "keycast.updateSettings", "false", "启用按键回显 HUD", "Enable Keycast HUD", "演示、教学或录屏时在屏幕上实时可视化展示按下的组合键", "Show pressed keystrokes on screen", "keycast enable anjian huixian"),
    def_hotkey!("kc-hk-toggle", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Essential, "Toggle Keycast", "快速开关按键回显快捷键", "Toggle Keycast Shortcut", "演示途中一键开启或关闭按键可视化", "Quickly toggle keycast on/off", "keycast hotkey"),
    def_choice!("kc-filter", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Essential, "keycast", "filterMode", "keycast.updateSettings", "\"smart_shortcuts\"", KEYCAST_FILTER_CHOICES, "按键过滤模式", "Keystroke Filter Mode", "智能仅显组合快捷键（打字不刷屏）或显示全部按键", "Filter which keystrokes appear", "keycast filterMode"),
    def_toggle!("kc-fn", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Standard, "keycast", "includeFunctionKeys", "keycast.updateSettings", "true", "包含功能键 (F1~F12 / Esc / Enter)", "Include Function Keys", "单独按下功能键时也展示回显", "Show standalone F1-F12/Esc/Enter keys", "includeFunctionKeys"),
    def_toggle!("kc-bypass-fs", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Standard, "keycast", "autoBypassFullscreen", "keycast.updateSettings", "true", "全屏游戏自动静默（PPT 演示保留）", "Auto-Bypass Fullscreen Games", "防游戏画面遮挡干扰", "Hide in fullscreen games", "keycast fullscreen"),
    def_toggle!("kc-merge", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "mergeRecentKeys", "keycast.updateSettings", "true", "连击相同按键自动合并计数 (x2 / x3)", "Merge Repeated Keys", "连续敲击同一按键时以角标计数更清爽", "Combine repeated presses with counter", "mergeRecentKeys"),
    def_int!("kc-duration", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "displayDurationMs", "keycast.updateSettings", "1500", 500, 5000, 250, "ms", "按键胶囊停留时长", "Display Duration", "松开按键后停留在屏幕上的毫秒数", "How long HUD remains visible", "displayDurationMs"),
    def_int!("kc-fontsize", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "fontSize", "keycast.updateSettings", "20", 14, 42, 2, "px", "键帽字体大小", "Font Size", "大屏投屏演示时可适当调大字号", "Keycap font size", "keycast fontSize"),
    def_int!("kc-opacity", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Advanced, "keycast", "opacity", "keycast.updateSettings", "90", 30, 100, 5, "%", "浮层整体不透明度", "HUD Opacity", "调节背景胶囊透光程度", "HUD opacity percent", "keycast opacity"),
    def_color!("kc-txt-col", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Advanced, "keycast", "textColor", "keycast.updateSettings", "\"#FFFFFF\"", "键帽文字颜色", "Text Color", "自定义按键文字前景色", "Keycap label color", "keycast textColor"),
    def_color!("kc-bg-col", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Advanced, "keycast", "backgroundColor", "keycast.updateSettings", "\"#111827\"", "浮层背景色", "Background Color", "自定义胶囊背景底色", "HUD capsule background", "keycast backgroundColor"),
    def_color!("kc-mod-col", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Advanced, "keycast", "modifierKeycapColor", "keycast.updateSettings", "\"#3B82F6\"", "修饰键高亮色 (Ctrl/Alt/Shift)", "Modifier Key Color", "突出区分修饰键与普通键", "Accent color for modifier keycaps", "modifierKeycapColor"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 15. 聚光灯与鼠标特效 (spotlight) — spotlight.updateSettings
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("spot-enabled", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Essential, "spotlight", "enabled", "spotlight.updateSettings", "true", "启用聚光灯与鼠标演示特效", "Enable Spotlight & Mouse FX", "汇报演示时一键暗角聚焦或平滑放大光标区域", "Spotlight dim, zoom, click ripples & cursor trails", "spotlight enable juguangdeng"),
    def_toggle!("spot-dblctrl", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Essential, "spotlight", "triggerDoubleCtrl", "spotlight.updateSettings", "true", "双击 Ctrl 快速呼出聚光灯", "Double-Tap Ctrl to Trigger", "连按两次 Ctrl 即刻点亮聚光灯或放大镜", "Press Ctrl twice to toggle spotlight", "triggerDoubleCtrl"),
    def_choice!("spot-mode", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Essential, "spotlight", "doubleCtrlMode", "spotlight.updateSettings", "\"spotlight\"", SPOT_MODE_CHOICES, "呼出视觉形态", "Spotlight Mode", "暗角聚光圆圈或电影级平滑局部放大镜", "Choose spotlight dim or smooth zoom", "doubleCtrlMode"),
    def_toggle!("spot-shake", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "triggerShakeMouse", "spotlight.updateSettings", "false", "快速晃动鼠标自动定位光标", "Shake Mouse to Locate Cursor", "多屏找不到鼠标时快速摇晃一下立即聚焦高亮", "Quickly shake mouse to highlight cursor", "triggerShakeMouse"),
    def_toggle!("spot-bypass-fs", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "autoBypassFullscreen", "spotlight.updateSettings", "true", "全屏游戏自动静默特效", "Auto-Bypass Fullscreen Games", "防全屏游戏内误触（PPT 演示保留）", "Pause FX in fullscreen games", "spotlight fullscreen"),
    def_int!("spot-size", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "spotlightSize", "spotlight.updateSettings", "220", 100, 480, 20, "px", "聚光灯圆环直径", "Spotlight Diameter", "控制高亮可视圆圈大小", "Diameter of spotlight circle", "spotlightSize"),
    def_int!("spot-zoom-lvl", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Advanced, "spotlight", "zoomLevel", "spotlight.updateSettings", "200", 125, 400, 25, "%", "平滑放大镜默认倍率", "Zoom Magnification", "放大模式下支持滚轮实时无级微调", "Default zoom percentage", "zoomLevel"),
    def_toggle!("spot-zoom-follow", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Advanced, "spotlight", "zoomFollowCursor", "spotlight.updateSettings", "true", "放大镜画面实时跟随光标平移", "Zoom Follows Cursor", "移动鼠标平滑跟拍局部细节", "Pan magnified viewport with cursor", "zoomFollowCursor"),

    def_toggle!("spot-ripple-en", "spotlight", "", "点击水波纹与流光轨迹", "Click Ripples & Cursor Trails", SettingLevel::Essential, "spotlight", "clickRippleEnabled", "spotlight.updateSettings", "false", "启用鼠标点击水波纹特效", "Enable Click Ripples", "微视口局部渲染，0 专注助手免打扰冲突", "Render localized click ripples", "clickRippleEnabled"),
    def_color!("spot-l-col", "spotlight", "", "点击水波纹与流光轨迹", "Click Ripples & Cursor Trails", SettingLevel::Advanced, "spotlight", "leftClickColor", "spotlight.updateSettings", "\"#3B82F6\"", "左键点击波纹颜色", "Left-Click Color", "区分左键点击动作", "Left click ripple color", "leftClickColor"),
    def_color!("spot-r-col", "spotlight", "", "点击水波纹与流光轨迹", "Click Ripples & Cursor Trails", SettingLevel::Advanced, "spotlight", "rightClickColor", "spotlight.updateSettings", "\"#F43F5E\"", "右键点击波纹颜色", "Right-Click Color", "区分右键点击动作", "Right click ripple color", "rightClickColor"),
    def_color!("spot-m-col", "spotlight", "", "点击水波纹与流光轨迹", "Click Ripples & Cursor Trails", SettingLevel::Advanced, "spotlight", "middleClickColor", "spotlight.updateSettings", "\"#10B981\"", "中键点击波纹颜色", "Middle-Click Color", "区分中键点击动作", "Middle click ripple color", "middleClickColor"),
    def_toggle!("spot-trail-en", "spotlight", "", "点击水波纹与流光轨迹", "Click Ripples & Cursor Trails", SettingLevel::Essential, "spotlight", "mouseTrailEnabled", "spotlight.updateSettings", "false", "启用鼠标移动流光轨迹", "Enable Cursor Trail", "演示移动鼠标时呈现优美流畅尾迹", "Render smooth motion trail behind cursor", "mouseTrailEnabled"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 16. 远程控制增强 (remote_boost) — remote.updateSettings
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("rem-enabled", "remote_boost", "", "远程桌面核心增强", "Remote Boost Core", SettingLevel::Essential, "remote", "enabled", "remote.updateSettings", "false", "启用远程控制增强引擎", "Enable Remote Boost", "在 ToDesk / 向日葵 / RDP / AnyDesk 等远控会话中自动护航", "Optimize hotkeys and modifier state in remote sessions", "remote enable yuankong"),
    def_toggle!("rem-tunnel", "remote_boost", "", "远程桌面核心增强", "Remote Boost Core", SettingLevel::Essential, "remote", "hotkeyTunnelEnabled", "remote.updateSettings", "true", "远控热键直通隧道", "Hotkey Passthrough Tunnel", "远程桌面在前台时自动放行组合键直达远端主机", "Pass hotkeys directly into remote desktop", "hotkeyTunnelEnabled"),
    def_toggle!("rem-flush-en", "remote_boost", "", "远程桌面核心增强", "Remote Boost Core", SettingLevel::Standard, "remote", "emergencyFlushEnabled", "remote.updateSettings", "true", "启用防卡键急救冲刷", "Enable Stuck-Key Flush", "远控切回本地后 Ctrl/Alt/Win 卡死时一键释放全部修饰键", "Unstick Ctrl/Alt/Shift/Win modifiers instantly", "emergencyFlushEnabled"),
    def_toggle!("rem-dbl-rctrl", "remote_boost", "", "远程桌面核心增强", "Remote Boost Core", SettingLevel::Standard, "remote", "doubleRightCtrlTrigger", "remote.updateSettings", "false", "双击右侧 Ctrl 瞬间释放卡住按键", "Double Right-Ctrl Emergency Flush", "单手快速双击右 Ctrl 即可解救卡键", "Tap Right-Ctrl twice to flush stuck keys", "doubleRightCtrlTrigger"),
    def_toggle!("rem-ime", "remote_boost", "", "远程桌面核心增强", "Remote Boost Core", SettingLevel::Standard, "remote", "imeSanitizerEnabled", "remote.updateSettings", "true", "远控切回自动净化本地输入法状态", "IME State Sanitizer", "防止从远端切回本机时中文输入法错乱失灵", "Sanitize local IME state when leaving remote window", "imeSanitizerEnabled"),
    def_text!("rem-shortcut", "remote_boost", "", "远程桌面核心增强", "Remote Boost Core", SettingLevel::Advanced, "remote", "emergencyShortcut", "remote.updateSettings", "\"Ctrl+Alt+Backspace\"", "一键急救冲刷快捷键", "Emergency Flush Shortcut", "默认 Ctrl+Alt+Backspace", "Shortcut to flush stuck modifier keys", "emergencyShortcut"),
];

pub fn find_page_by_id(id: &str) -> Option<&'static PageDef> {
    PAGES.iter().find(|p| p.id == id)
}

pub fn find_setting_by_id(id: &str) -> Option<&'static SettingDef> {
    SETTINGS_SCHEMA.iter().find(|d| d.id == id)
}

/// 按点路径（如 "snapZones.triggerMode" 或 "copyToClipboard"）在域缓存 JSON 中读取值
pub fn read_dotted_value<'a>(root: &'a Value, dotted: &str) -> Option<&'a Value> {
    if dotted.is_empty() {
        return None;
    }
    let mut cur = root;
    for seg in dotted.split('.') {
        cur = cur.get(seg)?;
    }
    Some(cur)
}

/// 按点路径向域缓存 JSON 写入值（自动创建中间对象）
pub fn write_dotted_value(root: &mut Value, dotted: &str, value: Value) {
    if dotted.is_empty() {
        return;
    }
    if !root.is_object() {
        *root = json!({});
    }
    let parts: Vec<&str> = dotted.split('.').collect();
    let mut cur = root;
    for seg in &parts[..parts.len() - 1] {
        if !cur.is_object() {
            *cur = json!({});
        }
        let map = cur.as_object_mut().unwrap();
        cur = map.entry((*seg).to_string()).or_insert_with(|| json!({}));
    }
    if !cur.is_object() {
        *cur = json!({});
    }
    cur.as_object_mut()
        .unwrap()
        .insert(parts[parts.len() - 1].to_string(), value);
}

/// 从分域状态缓存解析某设置项的当前有效值（缺省回落 default_json）
pub fn resolve_domain_value(domains: &HashMap<String, Value>, def: &SettingDef) -> Value {
    if let Some(dom) = domains.get(def.domain) {
        if let Some(v) = read_dotted_value(dom, def.field_path) {
            if !v.is_null() {
                return v.clone();
            }
        }
    }
    default_value(def)
}

pub fn default_value(def: &SettingDef) -> Value {
    serde_json::from_str(def.default_json).unwrap_or(Value::Null)
}

pub fn is_modified(domains: &HashMap<String, Value>, def: &SettingDef) -> bool {
    if matches!(
        def.kind,
        ControlKind::HotkeyRow | ControlKind::ActionRow | ControlKind::InfoBanner | ControlKind::PathPicker
    ) {
        return false;
    }
    // 域尚未加载或后端未返回该字段时视为默认态，避免懒加载切页时计数虚高
    let Some(dom) = domains.get(def.domain) else {
        return false;
    };
    let Some(cur) = read_dotted_value(dom, def.field_path) else {
        return false;
    };
    if cur.is_null() {
        return false;
    }
    let dft = default_value(def);
    match (cur, &dft) {
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(fa), Some(fb)) => (fa - fb).abs() > 1e-6,
            _ => a != b,
        },
        (Value::String(a), Value::Number(b)) => match (a.trim().parse::<f64>().ok(), b.as_f64()) {
            (Some(fa), Some(fb)) => (fa - fb).abs() > 1e-6,
            _ => true,
        },
        (Value::Number(a), Value::String(b)) => match (a.as_f64(), b.trim().parse::<f64>().ok()) {
            (Some(fa), Some(fb)) => (fa - fb).abs() > 1e-6,
            _ => true,
        },
        (Value::String(a), Value::String(b)) => !a.trim().eq_ignore_ascii_case(b.trim()),
        _ => cur != &dft,
    }
}

/// 构造真实后端更新 RPC 载荷（支持嵌套对象如 `snapZones.enabled` -> `{"snapZones": {"enabled": v}}`）
pub fn build_domain_update_rpc(def: &SettingDef, new_value: Value) -> Option<(String, Value)> {
    if def.rpc_method.is_empty() || def.field_path.is_empty() {
        return None;
    }
    if def.rpc_method == "autoStart.set" {
        return Some(("autoStart.set".to_string(), json!({ "enabled": new_value })));
    }
    if def.domain == "general" && def.field_path == "logRetentionDays" {
        let num = new_value
            .as_str()
            .and_then(|s| s.parse::<i64>().ok())
            .or_else(|| new_value.as_i64())
            .unwrap_or(7);
        return Some((
            def.rpc_method.to_string(),
            json!({ "logRetentionDays": num }),
        ));
    }
    let mut payload = json!({});
    write_dotted_value(&mut payload, def.field_path, new_value);
    Some((def.rpc_method.to_string(), payload))
}

pub fn count_modified_settings(domains: &HashMap<String, Value>) -> usize {
    SETTINGS_SCHEMA
        .iter()
        .filter(|d| is_modified(domains, d))
        .count()
}

pub struct QueryFilter<'a> {
    pub page_id: &'a str,
    pub sub_tab: &'a str,
    pub search_query: &'a str,
    pub modified_only: bool,
    pub view_mode: SettingsViewMode,
    pub page_advanced_expanded: bool,
}

pub struct QueryOutcome {
    pub primary_items: Vec<&'static SettingDef>,
    pub advanced_items: Vec<&'static SettingDef>,
    pub hidden_advanced_count: usize,
}

pub fn query_settings(
    domains: &HashMap<String, Value>,
    i18n: &SettingsI18n,
    filter: &QueryFilter<'_>,
) -> QueryOutcome {
    let q = filter.search_query.trim().to_ascii_lowercase();
    let is_global_search = !q.is_empty();
    let tokens: Vec<&str> = q.split_whitespace().collect();
    let max_direct = filter.view_mode.max_direct_level();

    let mut primary_items = Vec::new();
    let mut advanced_items = Vec::new();
    let mut hidden_advanced_count = 0usize;

    for def in SETTINGS_SCHEMA {
        if !is_global_search {
            if def.page_id != filter.page_id {
                continue;
            }
            if !def.tab_id.is_empty() && !filter.sub_tab.is_empty() && def.tab_id != filter.sub_tab {
                continue;
            }
        }
        if filter.modified_only && !is_modified(domains, def) {
            continue;
        }
        if is_global_search {
            let label = i18n.t(def.label_key, i18n.pick(def.fallback_zh, def.fallback_en)).to_ascii_lowercase();
            let desc = i18n.t(def.desc_key, i18n.pick(def.desc_fallback_zh, def.desc_fallback_en)).to_ascii_lowercase();
            let hay = format!(
                "{} {} {} {} {} {} {} {}",
                label,
                desc,
                def.fallback_zh.to_ascii_lowercase(),
                def.fallback_en.to_ascii_lowercase(),
                def.section_zh.to_ascii_lowercase(),
                def.keywords.to_ascii_lowercase(),
                def.page_id,
                def.id
            );
            if !tokens.iter().all(|t| hay.contains(t)) {
                continue;
            }
        }

        if is_global_search || filter.modified_only || def.level <= max_direct {
            primary_items.push(def);
        } else {
            hidden_advanced_count += 1;
            if filter.page_advanced_expanded {
                advanced_items.push(def);
            }
        }
    }

    QueryOutcome {
        primary_items,
        advanced_items,
        hidden_advanced_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 自动化契约守卫：确保 0 重复 ID、0 裸 config.set 猜键名、0「极客」字样、24 页完整覆盖
    #[test]
    fn schema_enforces_real_rpc_contracts_zero_geek_wording_and_24_pages() {
        assert_eq!(PAGES.len(), 24);
        assert!(find_page_by_id("workflows").is_some());
        assert!(find_page_by_id("todo").is_some());

        let allowed_rpcs: HashSet<&str> = [
            "autoStart.set",
            "general.updateSettings",
            "capture.updateSettings",
            "recording.updateSettings",
            "ocr.updateSettings",
            "translate.updateSettings",
            "clipboard.updateSettings",
            "gesture.updateSettings",
            "hotcorner.updateSettings",
            "textExpander.updateSettings",
            "windowManager.updateSettings",
            "keyboardRemapper.updateSettings",
            "search.saveSettings",
            "dialog.updateConfig",
            "system.updateShellMenuConfig",
            "picasaViewer.updateSettings",
            "keycast.updateSettings",
            "spotlight.updateSettings",
            "remote.updateSettings",
            "hotkey.rebind",
        ]
        .into_iter()
        .collect();

        let mut seen = HashSet::new();
        for def in SETTINGS_SCHEMA {
            assert!(seen.insert(def.id), "duplicate setting id: {}", def.id);
            assert!(find_page_by_id(def.page_id).is_some(), "unknown page {}", def.page_id);
            assert!(
                !def.fallback_zh.contains("极客") && !def.desc_fallback_zh.contains("极客"),
                "forbidden wording '极客' in {}",
                def.id
            );
            if !matches!(def.kind, ControlKind::ActionRow | ControlKind::InfoBanner) {
                assert!(
                    allowed_rpcs.contains(def.rpc_method),
                    "setting {} uses unregistered or raw RPC '{}'",
                    def.id,
                    def.rpc_method
                );
                assert_ne!(def.rpc_method, "config.set", "raw config.set forbidden in {}", def.id);
            }
            assert!(serde_json::from_str::<Value>(def.default_json).is_ok());
        }
        assert!(SETTINGS_SCHEMA.len() >= 130, "expected full 24-page schema coverage");
    }

    #[test]
    fn view_mode_filters_detail_levels_without_touching_plugins() {
        let domains = HashMap::new();
        let i18n = SettingsI18n::from_tag("zh");
        let simple = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "general",
                sub_tab: "",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Simple,
                page_advanced_expanded: false,
            },
        );
        let standard = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "general",
                sub_tab: "",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
            },
        );
        let advanced = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "general",
                sub_tab: "",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Advanced,
                page_advanced_expanded: false,
            },
        );
        assert!(simple.primary_items.len() < standard.primary_items.len());
        assert!(standard.primary_items.len() < advanced.primary_items.len());
        assert_eq!(advanced.hidden_advanced_count, 0);
        assert!(simple.hidden_advanced_count > 0);
    }

    #[test]
    fn sidebar_hides_disabled_core_modules_strictly() {
        let mut active = HashSet::new();
        active.insert("capture".to_string());
        assert!(is_page_visible_in_sidebar(find_page_by_id("general").unwrap(), &active));
        assert!(is_page_visible_in_sidebar(find_page_by_id("workflows").unwrap(), &active));
        assert!(is_page_visible_in_sidebar(find_page_by_id("todo").unwrap(), &active));
        assert!(is_page_visible_in_sidebar(find_page_by_id("capture").unwrap(), &active));
        assert!(!is_page_visible_in_sidebar(find_page_by_id("gesture").unwrap(), &active));
        assert!(!is_page_visible_in_sidebar(find_page_by_id("spotlight").unwrap(), &active));
    }

    #[test]
    fn is_modified_compares_numbers_and_booleans_accurately() {
        let mut domains = HashMap::new();
        let def_int = find_setting_by_id("clip-max-items").unwrap();
        assert!(!is_modified(&domains, def_int));
        domains.insert("clipboard".to_string(), json!({ "maxItems": 5000 }));
        assert!(!is_modified(&domains, def_int));
        domains.insert("clipboard".to_string(), json!({ "maxItems": 1000 }));
        assert!(is_modified(&domains, def_int));
        assert_eq!(count_modified_settings(&domains), 1);
    }
}
