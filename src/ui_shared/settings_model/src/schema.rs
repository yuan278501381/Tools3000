// ─────────────────────────────────────────────────────────────────────────────
// schema.rs — 全量 24 页设置中心真后端 RPC 契约单一事实源 (SSOT)
//
// 铁律:
//   1. 100% 绑定原版真实 C++ *.getSettings / *.updateSettings / *.saveSettings RPC 契约，
//      彻底消灭裸 config.set 与猜测错位键名；
//   2. 视图模式（简洁 Simple / 标准 Standard / 高级 Advanced）仅控制设置展示层级，
//      绝对不允许调用 plugins.setEnabled 擅自开关任何功能模块；
//   3. 侧边栏严格自动隐藏用户已停用的功能模块，并在全局搜索命中时提示一键启用；
//   4. 全库 0 处禁用营销字样、0 处原生 Unicode Emoji。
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
    /// 定点浮点步进器：`min_val` / `max_val` / `step_val` 以百分位整数（×100）存储
    /// （例如 `125..=400` step `25` 对应真实浮点 `1.25..=4.00` step `0.25`；
    /// `3..=100` step `4` 对应真实浮点 `0.03..=1.00` step `0.04`）。
    /// 写回后端 RPC 与写入域状态缓存时自动规范化为真实浮点数（保留 2 位小数精度）。
    FloatStepper,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepCondition {
    Truthy,
    Falsy,
    Equals(&'static str),
    NotEquals(&'static str),
    OneOf(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepUnmetBehavior {
    /// 条件未满足时彻底隐藏，且不计入「展开更多可调选项」计数
    Hide,
    /// 条件未满足时保留行但灰显禁交互，并附因果提示徽标
    Disable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingDependency {
    /// 父级 Schema 项 ID；若父开关位于专属工作台（无 Schema 项），传空串改用 domain + field_path
    pub parent_id: &'static str,
    pub domain: &'static str,
    pub field_path: &'static str,
    pub condition: DepCondition,
    pub on_unmet: DepUnmetBehavior,
    pub hint_zh: &'static str,
    pub hint_en: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DependencyEval {
    Met,
    Hidden,
    Disabled(&'static str),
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
    /// 该域 JSON 中的点路径（如 "copyToClipboard" 或 "settings.quickSwitch.replaceAltTab"）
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
    /// IntStepper 为整数原值；FloatStepper 为百分位整数（×100）
    pub min_val: i32,
    /// IntStepper 为整数原值；FloatStepper 为百分位整数（×100）
    pub max_val: i32,
    /// IntStepper 为整数步长；FloatStepper 为百分位步长（×100）
    pub step_val: i32,
    pub unit: &'static str,
    pub choices: &'static [ChoiceOption],
    /// HotkeyRow 专用后端热键名，或 ActionRow 专用动作按钮文案
    pub hotkey_or_action: &'static str,
    /// 次级按钮文案（如路径选择器的“打开目录”或双按钮行）
    pub secondary_action: &'static str,
    pub danger_action: bool,
    /// 声明式父子/互斥联动规则（单一事实源，驱动隐藏、灰显与同簇共进退）
    pub depends_on: Option<SettingDependency>,
    /// 企业策略只读锁定布尔标志字段名（位于同一 domain 下，如 "watermarkPolicyForced"）
    pub locked_by_flag: Option<&'static str>,
}

impl SettingDef {
    pub const fn with_dep(
        mut self,
        parent_id: &'static str,
        condition: DepCondition,
        on_unmet: DepUnmetBehavior,
        hint_zh: &'static str,
        hint_en: &'static str,
    ) -> Self {
        self.depends_on = Some(SettingDependency {
            parent_id,
            domain: "",
            field_path: "",
            condition,
            on_unmet,
            hint_zh,
            hint_en,
        });
        self
    }

    pub const fn with_domain_dep(
        mut self,
        domain: &'static str,
        field_path: &'static str,
        condition: DepCondition,
        on_unmet: DepUnmetBehavior,
        hint_zh: &'static str,
        hint_en: &'static str,
    ) -> Self {
        self.depends_on = Some(SettingDependency {
            parent_id: "",
            domain,
            field_path,
            condition,
            on_unmet,
            hint_zh,
            hint_en,
        });
        self
    }

    pub const fn with_lock(mut self, flag_field: &'static str) -> Self {
        self.locked_by_flag = Some(flag_field);
        self
    }
}

/// 将 Schema 中 `ActionRow` / `PathPicker` 按钮的中文默认文案映射为对应英文（供多语言回退零中文泄漏）
pub fn action_label_en(zh: &str) -> &str {
    match zh {
        "导出配置" => "Export Config",
        "导入配置" => "Import Config",
        "导出诊断日志" => "Export Diagnostic Logs",
        "打开日志目录" => "Open Log Folder",
        "重置所有设置" => "Reset All Settings",
        "立即体验截图" => "Try Screenshot Now",
        "打开目录" => "Open Folder",
        "救援屏外失踪窗口" => "Rescue Offscreen Windows",
        "还原全部托盘窗口" => "Restore All Tray Windows",
        other => other,
    }
}

/// 全局核心模块默认启用 ID 列表（设置中心与托盘菜单共享唯一事实源，含历史兼容别名）
pub const DEFAULT_ACTIVE_PLUGIN_IDS: &[&str] = &[
    "todo",
    "capture",
    "clipboard",
    "gesture",
    "text_expander",
    "textexpander",
    "window_manager",
    "windowmanager",
    "keyboard_remapper",
    "keyboardremapper",
    "search",
    "dialog_enhancer",
    "dialogenhancer",
    "file_locksmith",
    "filelocksmith",
    "picasa_viewer",
    "picasaviewer",
    "quick_look",
    "quicklook",
    "keycast",
    "spotlight",
    "remote_boost",
    "remote",
];

/// 生成默认全部核心模块启用集合（仅在离线预览或首次拉取未回包前使用）
pub fn default_active_plugins() -> HashSet<String> {
    DEFAULT_ACTIVE_PLUGIN_IDS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

pub const PAGES: &[PageDef] = &[
    // ── 系统设置 (4 页，含动作流) ────────────────────────────────────────────
    PageDef { id: "general", label_key: "nav.settings", subtitle_key: "navSubtitle.general", fallback_zh: "常规设置", fallback_en: "General", sub_fallback_zh: "启动权限、外观语言、默认文件管理器、云端备份与日志诊断", sub_fallback_en: "Startup, appearance, file manager, cloud backup & logs", category: PageCategory::System, icon_id: "settings", tone_hex: "#64748b", requires_plugin: None },
    PageDef { id: "plugins", label_key: "nav.plugins", subtitle_key: "navSubtitle.plugins", fallback_zh: "功能模块", fallback_en: "Modules", sub_fallback_zh: "自由启用或停用各项工具模块，停用模块零后台占用并自动隐藏侧栏入口", sub_fallback_en: "Enable or disable modules freely; disabled modules hide from sidebar", category: PageCategory::System, icon_id: "boxes", tone_hex: "#6366f1", requires_plugin: None },
    PageDef { id: "hotkeys", label_key: "nav.hotkeys", subtitle_key: "navSubtitle.hotkeys", fallback_zh: "快捷键一览", fallback_en: "Shortcuts", sub_fallback_zh: "统一管理全站 38+ 条全局快捷键、单键排除应用与功能内热键", sub_fallback_en: "Manage all global shortcuts, per-hotkey exclusions & contextual keys", category: PageCategory::System, icon_id: "command", tone_hex: "#0ea5e9", requires_plugin: None },
    PageDef { id: "workflows", label_key: "", subtitle_key: "", fallback_zh: "动作流与超级面板", fallback_en: "Workflows & Super Panel", sub_fallback_zh: "自由编排 4 段式多模态动作流、静默原位翻译替换与上下文超级面板", sub_fallback_en: "Compose custom multi-step action pipelines & context-aware Super Panel", category: PageCategory::System, icon_id: "zap", tone_hex: "#8b5cf6", requires_plugin: None },
    // ── 核心效率工具 (17 页，停用自动隐藏) ───────────────────────────────────
    PageDef { id: "capture", label_key: "nav.capture", subtitle_key: "navSubtitle.capture", fallback_zh: "截图与录屏", fallback_en: "Capture & Record", sub_fallback_zh: "截图输出、美化外壳、贴图分组、固定选区、录屏音频与演播室水印", sub_fallback_en: "Screenshot, beauty shell, pins, regions, recording & studio watermark", category: PageCategory::CoreTools, icon_id: "camera", tone_hex: "#f43f5e", requires_plugin: Some("capture") },
    PageDef { id: "history", label_key: "nav.history", subtitle_key: "navSubtitle.history", fallback_zh: "截图历史", fallback_en: "Capture History", sub_fallback_zh: "浏览近期截图缩略图，一键重新贴图、复制、另存或清理", sub_fallback_en: "Browse recent screenshots to pin, copy, save or remove", category: PageCategory::CoreTools, icon_id: "history", tone_hex: "#06b6d4", requires_plugin: Some("capture") },
    PageDef { id: "ocr", label_key: "nav.ocr", subtitle_key: "navSubtitle.ocr", fallback_zh: "文本识别与翻译", fallback_en: "OCR & Translate", sub_fallback_zh: "高精度离线 PP-OCRv6、三通道划词与截屏翻译及离线模型管理", sub_fallback_en: "Offline PP-OCRv6, multi-channel translation & offline model downloads", category: PageCategory::CoreTools, icon_id: "scan-text", tone_hex: "#10b981", requires_plugin: Some("capture") },
    PageDef { id: "clipboard", label_key: "nav.clipboard", subtitle_key: "navSubtitle.clipboard", fallback_zh: "历史剪贴板", fallback_en: "Clipboard History", sub_fallback_zh: "5000 条本地持久化历史、顺序粘贴队列、多屏定位与隐私保护", sub_fallback_en: "5000-item persistent history, paste queue, multi-monitor placement & privacy", category: PageCategory::CoreTools, icon_id: "clipboard-list", tone_hex: "#0ea5e9", requires_plugin: Some("clipboard") },
    PageDef { id: "gesture", label_key: "nav.gesture", subtitle_key: "navSubtitle.gesture", fallback_zh: "鼠标手势", fallback_en: "Mouse Gestures", sub_fallback_zh: "按目标管理手势规则与触发方式、自定义轨迹外观与防误触兼容", sub_fallback_en: "Scoped gesture rules, trigger pills, trail style & anti-mistouch guards", category: PageCategory::CoreTools, icon_id: "mouse", tone_hex: "#8b5cf6", requires_plugin: Some("gesture") },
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
    PageDef { id: "todo", label_key: "", subtitle_key: "", fallback_zh: "待办清单 (To Do)", fallback_en: "To Do List", sub_fallback_zh: "可独立固定到 Windows 任务栏的纯原生本地待办应用与快速录入", sub_fallback_en: "Standalone native local To Do app pin-ready for taskbar", category: PageCategory::CoreTools, icon_id: "square-check", tone_hex: "#2563eb", requires_plugin: Some("todo") },
    PageDef { id: "remote_boost", label_key: "nav.remote_boost", subtitle_key: "navSubtitle.remote_boost", fallback_zh: "远程控制增强", fallback_en: "Remote Boost", sub_fallback_zh: "远程桌面热键隧道直通、输入法防卡死、一键急救冲刷与客户端白名单", sub_fallback_en: "RDP/ToDesk hotkey tunnel, IME sanitizer, stuck-key flush & whitelist", category: PageCategory::CoreTools, icon_id: "cast", tone_hex: "#14b8a6", requires_plugin: Some("remote_boost") },
    // ── 洞察与关于 (3 页) ────────────────────────────────────────────────────
    PageDef { id: "stats", label_key: "nav.stats", subtitle_key: "navSubtitle.stats", fallback_zh: "按键统计", fallback_en: "Key Statistics", sub_fallback_zh: "今日/历史敲击指标、周期趋势与 104/87/60 键机械键盘热力图", sub_fallback_en: "Daily & lifetime stats, trend history & keyboard heatmap", category: PageCategory::Insights, icon_id: "chart-column", tone_hex: "#22c55e", requires_plugin: None },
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
    PageTabDef { page_id: "gesture", id: "rules", label_zh: "手势规则", label_en: "Gesture Rules", icon_id: "mouse" },
    PageTabDef { page_id: "gesture", id: "appearance", label_zh: "外观与演示", label_en: "Appearance", icon_id: "palette" },
    PageTabDef { page_id: "gesture", id: "algorithm", label_zh: "防误触与兼容", label_en: "Guards & Engine", icon_id: "sliders-horizontal" },
    // WindowManager 4 Tabs
    PageTabDef { page_id: "window_manager", id: "snap_zones", label_zh: "SnapZones 分屏", label_en: "SnapZones", icon_id: "layout-grid" },
    PageTabDef { page_id: "window_manager", id: "workspaces", label_zh: "Workspaces 工作区", label_en: "Workspaces", icon_id: "app-window" },
    PageTabDef { page_id: "window_manager", id: "quick_switch", label_zh: "Quick Switch 切窗", label_en: "Quick Switch", icon_id: "layers" },
    PageTabDef { page_id: "window_manager", id: "utilities", label_zh: "窗口轻工具与热键", label_en: "Utilities & Keys", icon_id: "wrench" },
    // Search 4 Tabs
    PageTabDef { page_id: "search", id: "general", label_zh: "行为与热键", label_en: "Behavior & Keys", icon_id: "search" },
    PageTabDef { page_id: "search", id: "service", label_zh: "排除、索引与内存", label_en: "Exclusions & Service", icon_id: "database" },
    PageTabDef { page_id: "search", id: "integration", label_zh: "外部 CLI 与 MCP", label_en: "CLI & MCP", icon_id: "terminal" },
    PageTabDef { page_id: "search", id: "syntax", label_zh: "搜索语法手册", label_en: "Syntax Guide", icon_id: "book-open" },
    // Clipboard 2 Tabs
    PageTabDef { page_id: "clipboard", id: "behavior", label_zh: "常规与行为", label_en: "Behavior & Display", icon_id: "sliders-horizontal" },
    PageTabDef { page_id: "clipboard", id: "privacy", label_zh: "数据与隐私", label_en: "Data & Privacy", icon_id: "database" },
    // Keyboard Remapper 2 Tabs
    PageTabDef { page_id: "keyboard_remapper", id: "rules", label_zh: "映射规则", label_en: "Mapping Rules", icon_id: "layers" },
    PageTabDef { page_id: "keyboard_remapper", id: "filters", label_zh: "透传与排除", label_en: "Passthrough & Exclusions", icon_id: "sliders-horizontal" },
    // Dialog Enhancer 2 Tabs
    PageTabDef { page_id: "dialog_enhancer", id: "behavior", label_zh: "行为与快捷键", label_en: "Behavior & Shortcuts", icon_id: "sliders-horizontal" },
    PageTabDef { page_id: "dialog_enhancer", id: "lists", label_zh: "收藏与名单", label_en: "Favorites & Lists", icon_id: "layers" },
];

/// 全局搜索内置全文检索格式分类定义（设置中心与搜索窗 100% 共享单一事实源）
#[derive(Debug, Clone, Copy)]
pub struct ContentFormatCategory {
    pub id: &'static str,
    pub label_key: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub icon_id: &'static str,
    pub extensions: &'static [&'static str],
}

/// 完整对齐 C++ `SearchPlugin` 全部内置全文检索格式（155 种，4 大领域分组）
pub const SEARCH_CONTENT_FORMAT_CATEGORIES: &[ContentFormatCategory] = &[
    ContentFormatCategory {
        id: "code",
        label_key: "search.catCode",
        label_zh: "源代码与脚本",
        label_en: "Code & Scripts",
        icon_id: "code",
        extensions: &[
            "cpp", "cc", "cxx", "c", "h", "hpp", "hxx", "inl", "cs",
            "rs", "go", "zig", "v", "nim", "odin", "d",
            "java", "kt", "kts", "scala", "groovy", "dart", "swift", "m", "mm",
            "ts", "tsx", "js", "jsx", "mjs", "cjs", "vue", "svelte", "astro",
            "html", "htm", "css", "scss", "sass", "less",
            "py", "pyw", "rb", "php", "pl", "pm", "lua",
            "sh", "bash", "zsh", "ps1", "psm1", "psd1", "bat", "cmd", "vbs", "ahk", "au3",
            "sql", "prc", "fnc", "trg", "pks", "pkb", "pls", "ch", "pld",
            "asm", "s", "glsl", "hlsl", "vert", "frag", "geom", "comp", "shader", "wgsl",
        ],
    },
    ContentFormatCategory {
        id: "docs",
        label_key: "search.catDocs",
        label_zh: "文档与办公表格",
        label_en: "Documents & Office",
        icon_id: "file-text",
        extensions: &[
            "doc", "dot", "docx", "docm", "dotx", "wps", "wpt", "odt", "rtf",
            "xls", "xlt", "xlsx", "xlsm", "xltx", "et", "ett", "ods", "csv", "tsv",
            "ppt", "pot", "pptx", "pptm", "potx", "dps", "dpt", "odp",
            "pdf", "ofd", "txt", "md", "markdown", "log", "tex", "bib", "rst", "adoc", "epub",
            "eml", "msg", "chm", "one", "diff", "patch", "org",
        ],
    },
    ContentFormatCategory {
        id: "config",
        label_key: "search.catConfig",
        label_zh: "配置与数据定义",
        label_en: "Config & Data",
        icon_id: "sliders-horizontal",
        extensions: &[
            "json", "jsonc", "json5", "yaml", "yml", "toml", "xml", "xaml",
            "ini", "cfg", "conf", "config", "env", "reg", "properties",
            "proto", "graphql", "gql", "thrift", "prisma", "schema", "avsc", "dbml",
            "lock", "plist", "prefs",
        ],
    },
    ContentFormatCategory {
        id: "design",
        label_key: "search.catDesign",
        label_zh: "工程图纸与矢量",
        label_en: "Design & CAD",
        icon_id: "palette",
        extensions: &["dxf", "dwg", "psd", "ai", "cdr", "xmind", "svg"],
    },
];

/// 返回单一事实源中内置全文检索格式总数量
pub fn builtin_content_format_count() -> usize {
    SEARCH_CONTENT_FORMAT_CATEGORIES
        .iter()
        .map(|cat| cat.extensions.len())
        .sum()
}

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

// ── 选项常量表（100% 与 C++ 后端白名单枚举一一对齐） ──────────────────────────
const FULLSCREEN_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "smart", label_key: "", fallback_zh: "智能避让", fallback_en: "Smart" },
    ChoiceOption { value: "strict_all", label_key: "", fallback_zh: "严格全避让", fallback_en: "Strict All" },
    ChoiceOption { value: "gesture_only", label_key: "", fallback_zh: "仅避让手势", fallback_en: "Gestures Only" },
    ChoiceOption { value: "off", label_key: "", fallback_zh: "关闭避让", fallback_en: "Off" },
];
const REGION_CHOICES: &[ChoiceOption] = &[ ChoiceOption { value: "auto", label_key: "general.regionAuto", fallback_zh: "跟随系统地区", fallback_en: "System region" }, ChoiceOption { value: "global", label_key: "general.regionGlobal", fallback_zh: "全球通用", fallback_en: "Global" },
    ChoiceOption { value: "CN", label_key: "general.regionChina", fallback_zh: "中国大陆", fallback_en: "Mainland China" }, ChoiceOption { value: "JP", label_key: "general.regionJapan", fallback_zh: "日本", fallback_en: "Japan" },
];
/// 对齐 UiI18n.h 的 auto + 16 官方语种
const UI_LANGUAGE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "跟随系统语言", fallback_en: "Follow System" },
    ChoiceOption { value: "zh-CN", label_key: "", fallback_zh: "简体中文", fallback_en: "Chinese (Simplified)" },
    ChoiceOption { value: "zh-TW", label_key: "", fallback_zh: "繁體中文", fallback_en: "Chinese (Traditional)" },
    ChoiceOption { value: "en-US", label_key: "", fallback_zh: "English", fallback_en: "English" },
    ChoiceOption { value: "ja-JP", label_key: "", fallback_zh: "日本語", fallback_en: "Japanese" },
    ChoiceOption { value: "ko-KR", label_key: "", fallback_zh: "한국어", fallback_en: "Korean" },
    ChoiceOption { value: "ru-RU", label_key: "", fallback_zh: "Русский", fallback_en: "Russian" },
    ChoiceOption { value: "pt-BR", label_key: "", fallback_zh: "Português (BR)", fallback_en: "Portuguese (Brazil)" },
    ChoiceOption { value: "es-ES", label_key: "", fallback_zh: "Español", fallback_en: "Spanish" },
    ChoiceOption { value: "de-DE", label_key: "", fallback_zh: "Deutsch", fallback_en: "German" },
    ChoiceOption { value: "fr-FR", label_key: "", fallback_zh: "Français", fallback_en: "French" },
    ChoiceOption { value: "pl-PL", label_key: "", fallback_zh: "Polski", fallback_en: "Polish" },
    ChoiceOption { value: "tr-TR", label_key: "", fallback_zh: "Türkçe", fallback_en: "Turkish" },
    ChoiceOption { value: "vi-VN", label_key: "", fallback_zh: "Tiếng Việt", fallback_en: "Vietnamese" },
    ChoiceOption { value: "it-IT", label_key: "", fallback_zh: "Italiano", fallback_en: "Italian" },
    ChoiceOption { value: "id-ID", label_key: "", fallback_zh: "Bahasa Indonesia", fallback_en: "Indonesian" },
    ChoiceOption { value: "ar-SA", label_key: "", fallback_zh: "العربية", fallback_en: "Arabic" },
];
const FONT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "内置思源黑体 500", fallback_en: "Bundled Noto Sans SC" },
    ChoiceOption { value: "system", label_key: "", fallback_zh: "系统默认字体", fallback_en: "System Default" },
];
const UI_SCALE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "智能高分屏自适应", fallback_en: "Auto (HiDPI Smart)" },
    ChoiceOption { value: "90", label_key: "", fallback_zh: "90% 紧凑", fallback_en: "90% Compact" },
    ChoiceOption { value: "100", label_key: "", fallback_zh: "100% 标准", fallback_en: "100% Standard" },
    ChoiceOption { value: "110", label_key: "", fallback_zh: "110% 舒适", fallback_en: "110% Comfortable" },
    ChoiceOption { value: "115", label_key: "", fallback_zh: "115% 较大", fallback_en: "115% Large" },
    ChoiceOption { value: "125", label_key: "", fallback_zh: "125% 大号", fallback_en: "125% Larger" },
    ChoiceOption { value: "135", label_key: "", fallback_zh: "135% 特大", fallback_en: "135% Extra Large" },
    ChoiceOption { value: "150", label_key: "", fallback_zh: "150% 极大", fallback_en: "150% Maximum" },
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
    ChoiceOption { value: "search", label_key: "", fallback_zh: "全局搜索", fallback_en: "Instant Search" },
    ChoiceOption { value: "translate", label_key: "", fallback_zh: "快速翻译", fallback_en: "Translate" },
    ChoiceOption { value: "pause_gesture", label_key: "", fallback_zh: "暂停/恢复手势", fallback_en: "Toggle Gesture" },
];
const LOG_LEVEL_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "trace", label_key: "", fallback_zh: "TRACE", fallback_en: "TRACE" },
    ChoiceOption { value: "debug", label_key: "", fallback_zh: "DEBUG", fallback_en: "DEBUG" },
    ChoiceOption { value: "info", label_key: "", fallback_zh: "INFO", fallback_en: "INFO" },
    ChoiceOption { value: "warn", label_key: "", fallback_zh: "WARN", fallback_en: "WARN" },
    ChoiceOption { value: "error", label_key: "", fallback_zh: "ERROR", fallback_en: "ERROR" },
];
const LOG_DAYS_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "3", label_key: "", fallback_zh: "3 天", fallback_en: "3 Days" },
    ChoiceOption { value: "7", label_key: "", fallback_zh: "7 天", fallback_en: "7 Days" },
    ChoiceOption { value: "14", label_key: "", fallback_zh: "14 天", fallback_en: "14 Days" },
    ChoiceOption { value: "30", label_key: "", fallback_zh: "30 天", fallback_en: "30 Days" },
    ChoiceOption { value: "0", label_key: "", fallback_zh: "永久保留", fallback_en: "Keep Forever" },
];
const CAP_FORMAT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "png", label_key: "", fallback_zh: "PNG", fallback_en: "PNG" },
    ChoiceOption { value: "jpg", label_key: "", fallback_zh: "JPG", fallback_en: "JPG" },
    ChoiceOption { value: "webp", label_key: "", fallback_zh: "WebP", fallback_en: "WebP" },
    ChoiceOption { value: "bmp", label_key: "", fallback_zh: "BMP", fallback_en: "BMP" },
];
const BEAUTY_STYLE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "canvas", label_key: "", fallback_zh: "渐变美学画布", fallback_en: "Gradient Canvas" },
    ChoiceOption { value: "macos_window", label_key: "", fallback_zh: "macOS 窗口外壳", fallback_en: "macOS Window" },
];
const BEAUTY_MAC_THEME_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "自适应图片明暗", fallback_en: "Auto" },
    ChoiceOption { value: "light", label_key: "", fallback_zh: "浅色窗口栏", fallback_en: "Light" },
    ChoiceOption { value: "dark", label_key: "", fallback_zh: "深色窗口栏", fallback_en: "Dark" },
];
/// 对齐 CapturePage.tsx 与 src/capture/PluginEntry.cpp 的 8 大渐变美学背景预设
const BEAUTY_THEME_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "sunrise_coral", label_key: "", fallback_zh: "晨曦珊瑚", fallback_en: "Sunrise Coral" },
    ChoiceOption { value: "aurora_purple", label_key: "", fallback_zh: "极光紫境", fallback_en: "Aurora Purple" },
    ChoiceOption { value: "emerald_sea", label_key: "", fallback_zh: "翡翠碧海", fallback_en: "Emerald Sea" },
    ChoiceOption { value: "obsidian_dark", label_key: "", fallback_zh: "曜石深邃", fallback_en: "Obsidian Dark" },
    ChoiceOption { value: "minimal_light", label_key: "", fallback_zh: "极简素白", fallback_en: "Minimal Light" },
    ChoiceOption { value: "airy_glacier", label_key: "", fallback_zh: "清透冰川", fallback_en: "Airy Glacier" },
    ChoiceOption { value: "dusk_mountains", label_key: "", fallback_zh: "暮色远山", fallback_en: "Dusk Mountains" },
    ChoiceOption { value: "misty_lake_dawn", label_key: "", fallback_zh: "薄雾湖晨", fallback_en: "Misty Lake Dawn" },
];
const PIN_INTERACT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "text_first", label_key: "", fallback_zh: "选字优先", fallback_en: "Text First" },
    ChoiceOption { value: "drag_first", label_key: "", fallback_zh: "拖动优先", fallback_en: "Drag First" },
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
    ChoiceOption { value: "mp4_h264", label_key: "", fallback_zh: "MP4 (H.264)", fallback_en: "MP4 (H.264)" },
    ChoiceOption { value: "mp4_h265", label_key: "", fallback_zh: "MP4 (H.265)", fallback_en: "MP4 (H.265)" },
    ChoiceOption { value: "gif", label_key: "", fallback_zh: "GIF 动图", fallback_en: "GIF" },
    ChoiceOption { value: "webm_vp9", label_key: "", fallback_zh: "WebM (VP9)", fallback_en: "WebM (VP9)" },
];
/// 后端 recording.updateSettings 严格限定 0 | 3 | 5 | 10（整型序列化）
const REC_COUNTDOWN_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "不倒计时", fallback_en: "None" },
    ChoiceOption { value: "3", label_key: "", fallback_zh: "3 秒", fallback_en: "3s" },
    ChoiceOption { value: "5", label_key: "", fallback_zh: "5 秒", fallback_en: "5s" },
    ChoiceOption { value: "10", label_key: "", fallback_zh: "10 秒", fallback_en: "10s" },
];
/// 后端 recording.updateSettings 整型序列化：0 无限循环 / -1 仅播一次
const GIF_LOOP_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "无限循环播放", fallback_en: "Loop Forever" },
    ChoiceOption { value: "-1", label_key: "", fallback_zh: "仅播放一次", fallback_en: "Play Once" },
];
/// 后端 recording.updateSettings 整型序列化：1=2D / 2=3D
const STUDIO_ZOOM_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "1", label_key: "", fallback_zh: "2D 电影平滑推进", fallback_en: "2D Smooth" },
    ChoiceOption { value: "2", label_key: "", fallback_zh: "3D 透视景深运镜", fallback_en: "3D Perspective" },
];
/// 对齐 WatermarkRenderer.h WatermarkMode 整型枚举：0=图片 / 1=角落文字 / 2=全图平铺
const WATERMARK_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "品牌图片水印", fallback_en: "Logo Image" },
    ChoiceOption { value: "1", label_key: "", fallback_zh: "角落文字署名", fallback_en: "Corner Text" },
    ChoiceOption { value: "2", label_key: "", fallback_zh: "全图平铺防盗", fallback_en: "Tiled" },
];
/// 对齐 WatermarkRenderer.h WatermarkAnchor（截图水印 0..=4，视频水印 0..=5）
const WATERMARK_CAP_ANCHOR_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "左上角", fallback_en: "Top-Left" },
    ChoiceOption { value: "1", label_key: "", fallback_zh: "右上角", fallback_en: "Top-Right" },
    ChoiceOption { value: "2", label_key: "", fallback_zh: "左下角", fallback_en: "Bottom-Left" },
    ChoiceOption { value: "3", label_key: "", fallback_zh: "右下角", fallback_en: "Bottom-Right" },
    ChoiceOption { value: "4", label_key: "", fallback_zh: "画布正中", fallback_en: "Center" },
];
const WATERMARK_ANCHOR_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "左上角", fallback_en: "Top-Left" },
    ChoiceOption { value: "1", label_key: "", fallback_zh: "右上角", fallback_en: "Top-Right" },
    ChoiceOption { value: "2", label_key: "", fallback_zh: "左下角", fallback_en: "Bottom-Left" },
    ChoiceOption { value: "3", label_key: "", fallback_zh: "右下角", fallback_en: "Bottom-Right" },
    ChoiceOption { value: "4", label_key: "", fallback_zh: "画布正中", fallback_en: "Center" },
    ChoiceOption { value: "5", label_key: "", fallback_zh: "舞台自由定位", fallback_en: "Custom Position" },
];
/// 对齐 OcrEngine.cpp scriptMode 语种扩展包路由
const OCR_SCRIPT_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "中英日默认核心模型", fallback_en: "CJK / Latin Core" },
    ChoiceOption { value: "korean", label_key: "", fallback_zh: "韩语优先 (Korean)", fallback_en: "Korean" },
    ChoiceOption { value: "cyrillic", label_key: "", fallback_zh: "俄语 / 西里尔文 (Cyrillic)", fallback_en: "Cyrillic" },
    ChoiceOption { value: "arabic", label_key: "", fallback_zh: "阿拉伯语 (Arabic)", fallback_en: "Arabic" },
    ChoiceOption { value: "thai", label_key: "", fallback_zh: "泰语 (Thai)", fallback_en: "Thai" },
];
/// 对齐 CapturePage.tsx beautyShellPadding: -1 (自动) | 12 | 20 | 32 | 48 | 64
const BEAUTY_PAD_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "-1", label_key: "", fallback_zh: "智能自动留白", fallback_en: "Auto" },
    ChoiceOption { value: "12", label_key: "", fallback_zh: "12 px", fallback_en: "12 px" },
    ChoiceOption { value: "20", label_key: "", fallback_zh: "20 px", fallback_en: "20 px" },
    ChoiceOption { value: "32", label_key: "", fallback_zh: "32 px", fallback_en: "32 px" },
    ChoiceOption { value: "48", label_key: "", fallback_zh: "48 px", fallback_en: "48 px" },
    ChoiceOption { value: "64", label_key: "", fallback_zh: "64 px", fallback_en: "64 px" },
];
/// 对齐 SpotlightPage.tsx holdDurationMs 常用档位
const SPOT_HOLD_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "常亮", fallback_en: "Manual" },
    ChoiceOption { value: "800", label_key: "", fallback_zh: "0.8 秒", fallback_en: "0.8 s" },
    ChoiceOption { value: "1500", label_key: "", fallback_zh: "1.5 秒", fallback_en: "1.5 s" },
    ChoiceOption { value: "3000", label_key: "", fallback_zh: "3.0 秒", fallback_en: "3.0 s" },
    ChoiceOption { value: "5000", label_key: "", fallback_zh: "5.0 秒", fallback_en: "5.0 s" },
];
const OCR_ENGINE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "自动 (PP-OCRv6)", fallback_en: "Auto (PP-OCRv6)" },
    ChoiceOption { value: "ppocr_v4", label_key: "", fallback_zh: "离线 PP-OCR", fallback_en: "Offline PP-OCR" },
    ChoiceOption { value: "windows", label_key: "", fallback_zh: "Windows OCR", fallback_en: "Windows OCR" },
];
const OCR_WIN_LANG_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "自动跟随系统语言", fallback_en: "Auto" },
    ChoiceOption { value: "zh-Hans-CN", label_key: "", fallback_zh: "简体中文 (zh-Hans-CN)", fallback_en: "Chinese Simplified" },
    ChoiceOption { value: "zh-Hant-TW", label_key: "", fallback_zh: "繁體中文 (zh-Hant-TW)", fallback_en: "Chinese Traditional" },
    ChoiceOption { value: "en-US", label_key: "", fallback_zh: "英语 (en-US)", fallback_en: "English (US)" },
    ChoiceOption { value: "ja-JP", label_key: "", fallback_zh: "日语 (ja-JP)", fallback_en: "Japanese" },
    ChoiceOption { value: "ko-KR", label_key: "", fallback_zh: "韩语 (ko-KR)", fallback_en: "Korean" },
    ChoiceOption { value: "fr-FR", label_key: "", fallback_zh: "法语 (fr-FR)", fallback_en: "French" },
    ChoiceOption { value: "de-DE", label_key: "", fallback_zh: "德语 (de-DE)", fallback_en: "German" },
    ChoiceOption { value: "es-ES", label_key: "", fallback_zh: "西班牙语 (es-ES)", fallback_en: "Spanish" },
    ChoiceOption { value: "pt-BR", label_key: "", fallback_zh: "葡萄牙语 (pt-BR)", fallback_en: "Portuguese" },
    ChoiceOption { value: "ru-RU", label_key: "", fallback_zh: "俄语 (ru-RU)", fallback_en: "Russian" },
    ChoiceOption { value: "pl-PL", label_key: "", fallback_zh: "波兰语 (pl-PL)", fallback_en: "Polish" },
    ChoiceOption { value: "tr-TR", label_key: "", fallback_zh: "土耳其语 (tr-TR)", fallback_en: "Turkish" },
    ChoiceOption { value: "vi-VN", label_key: "", fallback_zh: "越南语 (vi-VN)", fallback_en: "Vietnamese" },
    ChoiceOption { value: "it-IT", label_key: "", fallback_zh: "意大利语 (it-IT)", fallback_en: "Italian" },
    ChoiceOption { value: "id-ID", label_key: "", fallback_zh: "印尼语 (id-ID)", fallback_en: "Indonesian" },
    ChoiceOption { value: "ar-SA", label_key: "", fallback_zh: "阿拉伯语 (ar-SA)", fallback_en: "Arabic" },
    ChoiceOption { value: "th-TH", label_key: "", fallback_zh: "泰语 (th-TH)", fallback_en: "Thai" },
];
const OCR_PRES_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "workbench", label_key: "", fallback_zh: "工作台窗口", fallback_en: "Workbench" },
    ChoiceOption { value: "ephemeral", label_key: "", fallback_zh: "轻盈悬浮窗", fallback_en: "Floating Card" },
    ChoiceOption { value: "pin", label_key: "", fallback_zh: "贴图原位选字", fallback_en: "Pin Live Text" },
    ChoiceOption { value: "silent_copy", label_key: "", fallback_zh: "静默直写剪贴板", fallback_en: "Silent Copy" },
];
const OCR_INPLACE_STYLE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "overlay", label_key: "", fallback_zh: "原图叠加层", fallback_en: "Overlay on Original" },
    ChoiceOption { value: "clean", label_key: "", fallback_zh: "纯净重排画布", fallback_en: "Clean Canvas" },
];
const TR_PRES_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "ephemeral", label_key: "", fallback_zh: "轻盈悬浮译文窗", fallback_en: "Floating Popup" },
    ChoiceOption { value: "workbench", label_key: "", fallback_zh: "双语对照工作台", fallback_en: "Workbench" },
    ChoiceOption { value: "pin", label_key: "", fallback_zh: "贴图原位覆盖译图", fallback_en: "In-Place Pin" },
];
const TR_PROVIDER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto_free", label_key: "", fallback_zh: "免费聚合双源", fallback_en: "Auto Free" },
    ChoiceOption { value: "openai_compatible", label_key: "", fallback_zh: "AI 大模型 (OpenAI 兼容)", fallback_en: "OpenAI Compatible" },
    ChoiceOption { value: "deepl", label_key: "", fallback_zh: "DeepL 专业接口", fallback_en: "DeepL" },
    ChoiceOption { value: "claude", label_key: "", fallback_zh: "Anthropic Claude", fallback_en: "Anthropic Claude" },
];
const TR_PROMPT_PRESET_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "accurate", label_key: "", fallback_zh: "精准忠实", fallback_en: "Accurate" },
    ChoiceOption { value: "academic", label_key: "", fallback_zh: "学术论文", fallback_en: "Academic" },
    ChoiceOption { value: "natural", label_key: "", fallback_zh: "自然口语", fallback_en: "Natural" },
    ChoiceOption { value: "code", label_key: "", fallback_zh: "代码技术", fallback_en: "Code & Tech" },
    ChoiceOption { value: "polish", label_key: "", fallback_zh: "润色改写", fallback_en: "Polish" },
    ChoiceOption { value: "custom", label_key: "", fallback_zh: "自定义提示词", fallback_en: "Custom" },
];
/// 对齐 src/capture/PluginEntry.cpp langToUi 真实输出值：zh-Hans / zh-Hant + 主流语种
const TR_LANG_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "zh-Hans", label_key: "", fallback_zh: "简体中文", fallback_en: "Chinese (Simplified)" },
    ChoiceOption { value: "zh-Hant", label_key: "", fallback_zh: "繁體中文", fallback_en: "Chinese (Traditional)" },
    ChoiceOption { value: "en", label_key: "", fallback_zh: "英语 (English)", fallback_en: "English" },
    ChoiceOption { value: "ja", label_key: "", fallback_zh: "日语 (日本語)", fallback_en: "Japanese" },
    ChoiceOption { value: "ko", label_key: "", fallback_zh: "韩语 (한국어)", fallback_en: "Korean" },
    ChoiceOption { value: "fr", label_key: "", fallback_zh: "法语 (Français)", fallback_en: "French" },
    ChoiceOption { value: "de", label_key: "", fallback_zh: "德语 (Deutsch)", fallback_en: "German" },
    ChoiceOption { value: "es", label_key: "", fallback_zh: "西班牙语 (Español)", fallback_en: "Spanish" },
    ChoiceOption { value: "ru", label_key: "", fallback_zh: "俄语 (Русский)", fallback_en: "Russian" },
    ChoiceOption { value: "pt", label_key: "", fallback_zh: "葡萄牙语 (Português)", fallback_en: "Portuguese" },
    ChoiceOption { value: "it", label_key: "", fallback_zh: "意大利语 (Italiano)", fallback_en: "Italian" },
    ChoiceOption { value: "vi", label_key: "", fallback_zh: "越南语 (Tiếng Việt)", fallback_en: "Vietnamese" },
    ChoiceOption { value: "id", label_key: "", fallback_zh: "印尼语 (Bahasa Indonesia)", fallback_en: "Indonesian" },
    ChoiceOption { value: "ar", label_key: "", fallback_zh: "阿拉伯语 (العربية)", fallback_en: "Arabic" },
    ChoiceOption { value: "pl", label_key: "", fallback_zh: "波兰语 (Polski)", fallback_en: "Polish" },
    ChoiceOption { value: "tr", label_key: "", fallback_zh: "土耳其语 (Türkçe)", fallback_en: "Turkish" },
];
const OCR_TIER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "mobile", label_key: "", fallback_zh: "轻量极速 (Mobile)", fallback_en: "Mobile Fast" },
    ChoiceOption { value: "server", label_key: "", fallback_zh: "服务端高精度 (Server)", fallback_en: "Server High-Accuracy" },
];
const OCR_LINE_BREAK_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "preserve", label_key: "", fallback_zh: "保留原行换行", fallback_en: "Preserve Line Breaks" },
    ChoiceOption { value: "smart_merge", label_key: "", fallback_zh: "智能段落合并", fallback_en: "Smart Paragraph Merge" },
    ChoiceOption { value: "single_line", label_key: "", fallback_zh: "合并为单行", fallback_en: "Merge to Single Line" },
];
const CLIP_DENSITY_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "comfortable", label_key: "", fallback_zh: "宽松卡片", fallback_en: "Comfortable Cards" },
    ChoiceOption { value: "standard", label_key: "", fallback_zh: "标准双行", fallback_en: "Standard Rows" },
    ChoiceOption { value: "compact", label_key: "", fallback_zh: "紧凑单行", fallback_en: "Compact Single-Line" },
];
const CLIP_HOVER_PREVIEW_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "single_only", label_key: "", fallback_zh: "仅单栏 / 极简模式（推荐）", fallback_en: "Single-Column / Minimal Only (Recommended)" },
    ChoiceOption { value: "always", label_key: "", fallback_zh: "始终开启", fallback_en: "Always On" },
    ChoiceOption { value: "off", label_key: "", fallback_zh: "关闭", fallback_en: "Off" },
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
const GESTURE_TRAIL_COLOR_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "自适应高对比", fallback_en: "Auto Contrast" },
    ChoiceOption { value: "custom", label_key: "", fallback_zh: "自定义固定颜色", fallback_en: "Custom Color" },
];
/// 后端 gesture.updateSettings 浮点字段：0 | 1.5 | 2.5 | 4
const GESTURE_OUTLINE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "无描边 (0 px)", fallback_en: "None (0 px)" },
    ChoiceOption { value: "1.5", label_key: "", fallback_zh: "精致微描边 (1.5 px)", fallback_en: "Fine (1.5 px)" },
    ChoiceOption { value: "2.5", label_key: "", fallback_zh: "标准清晰描边 (2.5 px)", fallback_en: "Medium (2.5 px)" },
    ChoiceOption { value: "4", label_key: "", fallback_zh: "醒目粗描边 (4 px)", fallback_en: "Bold (4 px)" },
];
/// 后端 gesture.updateSettings 枚举：动作浮标停靠位置（短标签确保居右 Segmented Control）
const GESTURE_HUD_POS_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "bottom", label_key: "", fallback_zh: "底部经典", fallback_en: "Bottom" },
    ChoiceOption { value: "center", label_key: "", fallback_zh: "屏幕居中", fallback_en: "Center" },
    ChoiceOption { value: "cursor", label_key: "", fallback_zh: "跟随光标", fallback_en: "Near Cursor" },
];
/// 后端 gesture.updateSettings 枚举：按住修饰键临时放行单次手势（短标签确保居右 Segmented Control）
const GESTURE_BYPASS_MOD_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "none", label_key: "", fallback_zh: "关闭", fallback_en: "Off" },
    ChoiceOption { value: "alt", label_key: "", fallback_zh: "Alt", fallback_en: "Alt" },
    ChoiceOption { value: "shift", label_key: "", fallback_zh: "Shift", fallback_en: "Shift" },
    ChoiceOption { value: "ctrl", label_key: "", fallback_zh: "Ctrl", fallback_en: "Ctrl" },
];
/// 后端 gesture.updateSettings 整型字段：0 | 300 | 500 | 800 | 1200 | 2000
const GESTURE_INIT_TIMEOUT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "不限时", fallback_en: "Off" },
    ChoiceOption { value: "300", label_key: "", fallback_zh: "300 ms", fallback_en: "300 ms" },
    ChoiceOption { value: "500", label_key: "", fallback_zh: "500 ms", fallback_en: "500 ms" },
    ChoiceOption { value: "800", label_key: "", fallback_zh: "800 ms", fallback_en: "800 ms" },
    ChoiceOption { value: "1200", label_key: "", fallback_zh: "1200 ms", fallback_en: "1200 ms" },
    ChoiceOption { value: "2000", label_key: "", fallback_zh: "2000 ms", fallback_en: "2000 ms" },
];
const WEB_SEARCH_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "bing", label_key: "", fallback_zh: "Bing 必应", fallback_en: "Bing" },
    ChoiceOption { value: "google", label_key: "", fallback_zh: "Google", fallback_en: "Google" },
    ChoiceOption { value: "baidu", label_key: "", fallback_zh: "百度", fallback_en: "Baidu" },
    ChoiceOption { value: "duckduckgo", label_key: "", fallback_zh: "DuckDuckGo", fallback_en: "DuckDuckGo" },
];
const SNAP_TRIGGER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "shift", label_key: "", fallback_zh: "按住 Shift 拖窗", fallback_en: "Hold Shift" },
    ChoiceOption { value: "right_click", label_key: "", fallback_zh: "拖窗时点击右键", fallback_en: "Right-Click Drag" },
    ChoiceOption { value: "edge", label_key: "", fallback_zh: "拖至屏幕边缘自动激活", fallback_en: "Screen Edge" },
];
/// 对齐 Rust window_kit UnrelatedWindowAction: keep | minimize | minimize_to_tray
const WS_UNRELATED_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "keep", label_key: "", fallback_zh: "保留原状", fallback_en: "Keep" },
    ChoiceOption { value: "minimize", label_key: "", fallback_zh: "最小化到任务栏", fallback_en: "Minimize" },
    ChoiceOption { value: "minimize_to_tray", label_key: "", fallback_zh: "收纳到系统托盘", fallback_en: "Minimize to Tray" },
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
    ChoiceOption { value: "bookmark", label_key: "", fallback_zh: "浏览器书签", fallback_en: "Bookmarks" },
    ChoiceOption { value: "system", label_key: "", fallback_zh: "系统命令", fallback_en: "System" },
    ChoiceOption { value: "shortcut", label_key: "", fallback_zh: "快捷方式", fallback_en: "Shortcuts" },
    ChoiceOption { value: "doc", label_key: "", fallback_zh: "文档", fallback_en: "Documents" },
    ChoiceOption { value: "image", label_key: "", fallback_zh: "图片", fallback_en: "Images" },
    ChoiceOption { value: "video", label_key: "", fallback_zh: "视频", fallback_en: "Videos" },
    ChoiceOption { value: "audio", label_key: "", fallback_zh: "音频", fallback_en: "Audio" },
    ChoiceOption { value: "archive", label_key: "", fallback_zh: "压缩包", fallback_en: "Archives" },
    ChoiceOption { value: "code", label_key: "", fallback_zh: "源码", fallback_en: "Code" },
    ChoiceOption { value: "folder", label_key: "", fallback_zh: "文件夹", fallback_en: "Folders" },
];
const SEARCH_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "name", label_key: "", fallback_zh: "仅文件名", fallback_en: "Filename Only" },
    ChoiceOption { value: "both", label_key: "", fallback_zh: "文件名 + 正文", fallback_en: "Name + Content" },
    ChoiceOption { value: "content", label_key: "", fallback_zh: "仅搜正文", fallback_en: "Content Only" },
];
const SEARCH_RANKING_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "balanced_frecency", label_key: "", fallback_zh: "启动器优先", fallback_en: "Launcher First" },
    ChoiceOption { value: "files_first", label_key: "", fallback_zh: "文件优先", fallback_en: "Files First" },
    ChoiceOption { value: "launcher_first", label_key: "", fallback_zh: "书签与开发", fallback_en: "Bookmarks & Dev" },
];
/// 对齐 SearchPlugin.cpp normalizeMemoryModeString: full_resident | idle_trim | idle_stop
const SEARCH_MEM_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "full_resident", label_key: "", fallback_zh: "全量常驻", fallback_en: "Full Resident" },
    ChoiceOption { value: "idle_trim", label_key: "", fallback_zh: "闲置收缩", fallback_en: "Idle Trim" },
    ChoiceOption { value: "idle_stop", label_key: "", fallback_zh: "闲置停服", fallback_en: "Idle Stop" },
];
const SEARCH_ICON_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "native", label_key: "", fallback_zh: "原生系统图标", fallback_en: "Native Icons" },
    ChoiceOption { value: "vector", label_key: "", fallback_zh: "极简矢量图标", fallback_en: "Vector Icons" },
];
/// 对齐 PathMemoryManager.cpp sanitizeRibbonPosition
const DIALOG_RIBBON_POS_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "top-right", label_key: "", fallback_zh: "顶部靠右", fallback_en: "Top-Right" },
    ChoiceOption { value: "top-center", label_key: "", fallback_zh: "顶部居中", fallback_en: "Top-Center" },
    ChoiceOption { value: "bottom-right", label_key: "", fallback_zh: "底部靠右", fallback_en: "Bottom-Right" },
    ChoiceOption { value: "bottom-center", label_key: "", fallback_zh: "底部居中", fallback_en: "Bottom-Center" },
];
/// 对齐 MessageBridge.cpp normalizePicasaDefaultZoomMode（8 档）
const PICASA_ZOOM_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto_dpi", label_key: "", fallback_zh: "智能 DPI", fallback_en: "Auto DPI" },
    ChoiceOption { value: "100", label_key: "", fallback_zh: "100% 原始像素", fallback_en: "100%" },
    ChoiceOption { value: "125", label_key: "", fallback_zh: "125%", fallback_en: "125%" },
    ChoiceOption { value: "150", label_key: "", fallback_zh: "150%", fallback_en: "150%" },
    ChoiceOption { value: "200", label_key: "", fallback_zh: "200%", fallback_en: "200%" },
    ChoiceOption { value: "300", label_key: "", fallback_zh: "300%", fallback_en: "300%" },
    ChoiceOption { value: "400", label_key: "", fallback_zh: "400%", fallback_en: "400%" },
    ChoiceOption { value: "fit", label_key: "", fallback_zh: "缩放铺满视口", fallback_en: "Fit Screen" },
];
/// 对齐 MessageBridge.cpp normalizePicasaDefaultWindowMode
const PICASA_WIN_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "overlay", label_key: "", fallback_zh: "经典浮动悬浮层", fallback_en: "Floating Overlay" },
    ChoiceOption { value: "windowed", label_key: "", fallback_zh: "独立标准窗口", fallback_en: "Standalone Window" },
];
const KEYCAST_FILTER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "smart_shortcuts", label_key: "", fallback_zh: "仅组合快捷键", fallback_en: "Smart Shortcuts" },
    ChoiceOption { value: "with_single_modifiers", label_key: "", fallback_zh: "快捷键 + 单修饰键", fallback_en: "+ Single Modifiers" },
    ChoiceOption { value: "all_keys", label_key: "", fallback_zh: "显示全部按键", fallback_en: "All Keys" },
];
const KEYCAST_ANIM_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "slide", label_key: "", fallback_zh: "阻尼滑入 (Slide)", fallback_en: "Slide" },
    ChoiceOption { value: "pop", label_key: "", fallback_zh: "气泡弹出 (Pop)", fallback_en: "Pop" },
    ChoiceOption { value: "fade", label_key: "", fallback_zh: "柔和渐现 (Fade)", fallback_en: "Fade" },
    ChoiceOption { value: "none", label_key: "", fallback_zh: "无动效", fallback_en: "None" },
];
const SPOT_TRAIL_COLOR_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "rainbow", label_key: "", fallback_zh: "幻彩光谱流转", fallback_en: "Rainbow Spectrum" },
    ChoiceOption { value: "accent", label_key: "", fallback_zh: "跟随主题强调色", fallback_en: "Brand Accent" },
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
    def_toggle!("gen-autostart", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Essential, "general", "autoStart", "autoStart.set", "false", "开机自动启动", "Start with Windows", "登录后静默驻留系统托盘，延迟 10 秒零抢占磁盘 I/O", "Launch silently into tray after sign-in", "autostart boot startup kaiji ziqidong"),
    def_toggle!("gen-admin", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Standard, "general", "runAsAdmin", "general.updateSettings", "true", "以管理员权限运行", "Run as Administrator", "允许在任务管理器、终端等提权窗口上响应热键与手势（切换后将按需提权或降权重启）", "Keep shortcuts and gestures active over elevated windows", "admin uac elevated guanliyuan"),
    def_toggle!("gen-min-tray", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Standard, "general", "minimizeToTray", "general.updateSettings", "true", "关闭设置窗最小化到托盘", "Minimize to Tray on Close", "点击关闭按钮时隐藏至托盘继续后台服务", "Hide to system tray instead of exiting", "minimize tray close tuopan"),
    def_toggle!("gen-auto-rel-mem", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Advanced, "general", "autoReleaseSettingsMemory", "general.updateSettings", "true", "关闭设置窗口后自动回收界面内存", "Auto-Release Settings Memory", "关闭设置面板并闲置片刻后自动归还渲染缓存，降低后台常驻内存", "Reclaim settings window memory automatically after closing", "memory release trim neicun"),
    def_choice!("gen-fullscreen", "general", "", "启动与运行权限", "Startup & Privilege", SettingLevel::Essential, "general", "fullscreenMode", "general.updateSettings", "\"smart\"", FULLSCREEN_CHOICES, "全屏游戏自动避让策略", "Fullscreen Game Auto-Yield", "智能避让模式下，全屏游戏自动静默鼠标手势与裸单键热键（保留组合键截图与 PPT 演示）；严格全避让静默全部热键；可在每条热键右侧避让弹窗内单独勾选「全屏强制生效」", "Smart mode pauses gestures & bare single-key hotkeys in fullscreen games while keeping modifier shortcuts & PPT working; Strict pauses all hotkeys; per-shortcut exemptions can be toggled in each shortcut's exclusion dialog", "fullscreen game dnd ppt quanping youxi birang"),

    def_choice!("gen-language", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Essential, "general", "language", "general.updateSettings", "\"auto\"", UI_LANGUAGE_CHOICES, "界面显示语言", "Interface Language", "默认跟随 Windows 系统语言，支持 16 官方语种即时切换无需重启", "Follow system display language or pick from 16 official locales", "language locale i18n yuyan"),
    def_choice!("gen-region", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Essential, "general", "regionPreference", "general.updateSettings", "\"auto\"", REGION_CHOICES, "地区偏好", "Region preference", "调整翻译服务推荐顺序和搜索示例，保留已配置的服务", "Adjust translation suggestions and search examples while keeping configured services", "region country localization diqu"),
    def_choice!("gen-ui-scale", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Essential, "general", "uiScale", "general.updateSettings", "\"auto\"", UI_SCALE_CHOICES, "全局界面缩放比例", "Global Interface Scale", "统一调节设置中心、命令面板、待办清单、剪贴板、窗口管理与截图工具栏的整体显示大小（支持高分屏智能放大）", "Uniformly scale Settings, Command Palette, To Do, Clipboard, Window Kit, and capture toolbars (with automatic HiDPI comfort boost)", "scale zoom dpi hidpi size suofang gaofenshu daxiao ziti"),
    def_choice!("gen-font", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Advanced, "general", "fontFamily", "general.updateSettings", "\"auto\"", FONT_CHOICES, "界面显示字体", "Interface Font", "默认使用内置单文件思源黑体 500，防系统残缺字体劫持", "Defaults to bundled Noto Sans SC 500", "font typography noto ziti"),
    def_choice!("gen-tray-theme", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Standard, "general", "trayIconTheme", "general.updateSettings", "\"system\"", TRAY_THEME_CHOICES, "托盘图标风格", "Tray Icon Style", "自定义系统托盘区图标的明暗与配色形态", "Customize tray icon appearance", "tray icon theme tuopan tubiao"),
    def_choice!("gen-tray-click", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Standard, "general", "trayLeftClickAction", "general.updateSettings", "\"double_click\"", TRAY_CLICK_CHOICES, "左键点击托盘图标行为", "Tray Left-Click Action", "单击或双击系统托盘图标时触发的动作", "Action performed when left-clicking tray icon", "tray left click zuojian"),
    def_choice!("gen-tray-feature", "general", "", "界面与托盘行为", "UI & Tray Behavior", SettingLevel::Standard, "general", "trayLeftClickFeature", "general.updateSettings", "\"screenshot\"", TRAY_FEATURE_CHOICES, "左键直达快捷功能", "Tray Left-Click Feature", "当左键行为设为“直达快捷功能”时执行的具体工具", "Feature launched on left-click", "tray feature shortcut")
        .with_dep("gen-tray-click", DepCondition::Equals("launch_feature"), DepUnmetBehavior::Hide, "仅当托盘左键行为设为「直达快捷功能」时生效", "Only active when tray left-click is set to 'Trigger Feature'"),

    def_toggle!("gen-check-updates", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Standard, "general", "checkUpdates", "general.updateSettings", "true", "自动检查新版本更新", "Check for Updates Automatically", "定期向官方通道查询新版本并温和提醒", "Check official release channel automatically", "update version check gengxin"),
    def_toggle!("gen-auto-dl", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Standard, "general", "autoDownloadUpdates", "general.updateSettings", "true", "检测到新版本后后台自动下载", "Auto-Download Updates", "闲时静默拉取签名安装包，就绪后一键安装", "Download signed installer in background", "auto download update")
        .with_dep("gen-check-updates", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先开启「自动检查新版本更新」", "Enable 'Auto Check for Updates' first"),
    def_toggle!("gen-update-mirror", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Standard, "general", "updateMirrorEnabled", "general.updateSettings", "true", "启用国内官方镜像加速更新下载", "Enable Official CDN Mirror for Updates", "自动在 Cloudflare R2 官方加速源与 GitHub Releases 间智能竞速择优，下载后仍强制本地校验官方 SHA-256 与数字签名", "Race Cloudflare R2 mirror against GitHub Releases for faster downloads, always verified against official SHA-256 checksums and code signatures", "update mirror cdn r2 cloudflare speed jiasu jingxiang gengxin"),
    def_toggle!("gen-changelog-upd", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Standard, "general", "showChangelogOnUpdate", "general.updateSettings", "true", "更新后弹出版本更新日志", "Show Release Notes After Update", "升级后首次启动展示本版新特性摘要", "Show What's New dialog after upgrade", "changelog whatsnew"),
    def_toggle!("gen-privacy-ping", "general", "", "版本更新与隐私透明", "Updates & Privacy", SettingLevel::Standard, "general", "anonymousUpdatePing", "general.updateSettings", "true", "匿名版本统计心跳（零设备 ID）", "Anonymous Version Ping", "仅统计大版本号与架构，不含任何设备标识或个人隐私", "Aggregate version stats only with zero personal IDs", "privacy ping telemetry yinsi"),

    def_choice!("gen-log-level", "general", "", "诊断日志与本地迁移", "Diagnostics & Local Backup", SettingLevel::Advanced, "general", "logLevel", "general.updateSettings", "\"info\"", LOG_LEVEL_CHOICES, "日志记录级别", "Log Level", "排查疑难问题时可临时切换至 DEBUG 或 TRACE", "Adjust diagnostic log verbosity", "log level debug trace rizhi"),
    def_choice!("gen-log-days", "general", "", "诊断日志与本地迁移", "Diagnostics & Local Backup", SettingLevel::Advanced, "general", "logRetentionDays", "general.updateSettings", "7", LOG_DAYS_CHOICES, "日志自动保留天数", "Log Retention Days", "过期历史日志将在启动时自动清理释放空间", "Automatically prune old diagnostic logs", "log retention days"),
    def_action!("gen-act-config-io", "general", "", "诊断日志与本地迁移", "Diagnostics & Local Backup", SettingLevel::Standard, "导出配置", "导入配置", false, "本地配置导出与导入", "Export / Import Local Config", "将全部个人设置、热键与规则导出为 JSON 文件或从备份恢复", "Export or import full JSON configuration", "export import config backup daochu daoru"),
    def_action!("gen-act-logs", "general", "", "诊断日志与本地迁移", "Diagnostics & Local Backup", SettingLevel::Standard, "导出诊断日志", "打开日志目录", false, "诊断日志导出与目录定位", "Diagnostic Logs", "一键打包脱敏运行日志与环境信息用于排障反馈", "Export diagnostic logs or open log folder", "export logs folder zhenduan"),
    def_action!("gen-act-reset", "general", "", "重置与恢复", "Danger Zone", SettingLevel::Advanced, "重置所有设置", "", true, "恢复全部出厂默认设置", "Reset All Settings", "危险操作：将清空所有自定义配置并还原出厂默认值（需二次确认）", "Reset all settings back to factory defaults", "reset default danger chongzhi"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 截图与录屏 (capture) — 4 页签全量真实 RPC (capture.* + recording.* + ocr.*)
    // ═══════════════════════════════════════════════════════════════════════════
    // Tab 1: screenshot
    def_hotkey!("cap-hk-shot", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Essential, "Screenshot", "区域截图快捷键", "Screenshot Shortcut", "按下立即冻结屏幕并进入智能窗口探测与标注模式", "Capture screen area with smart window detection", "screenshot hotkey f1 jietu"),
    def_hotkey!("cap-hk-repeat", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Repeat Last Capture", "重复上次选区截图", "Repeat Last Capture", "按上一次框选的精确像素区域瞬间复截", "Re-capture the exact last selection", "repeat capture region"),
    def_hotkey!("cap-hk-quick-fullscreen", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Quick Fullscreen Capture", "静默全屏截图", "Quick Fullscreen Capture", "跳过框选界面，直接将当前屏幕画面静默写入剪贴板或保存目录", "Silently capture the full screen directly without selection overlay", "quick fullscreen capture screenshot quanping jietu"),
    def_hotkey!("cap-hk-quick-window", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Quick Window Capture", "静默窗口截图", "Quick Window Capture", "跳过框选界面，直接静默截取当前活动窗口画面", "Silently capture the active window directly without selection overlay", "quick window capture screenshot chuangkou jietu"),
    def_hotkey!("cap-hk-delayed", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "Delayed Capture", "延时截图（倒计时截右键菜单）", "Delayed Capture (Countdown)", "按下后进入倒计时再冻结屏幕，便于截取右键菜单、下拉面板与悬停提示（默认未绑定）", "Start a countdown before freezing the screen to capture context menus, dropdowns, and tooltips (unbound by default)", "delayed capture countdown timer menu yanshi daojishi youjian caidan jietu"),
    def_int!("cap-delay-secs", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "capture", "captureDelaySeconds", "capture.updateSettings", "3", 1, 10, 1, "s", "默认延时截图时长", "Default Delayed Capture Countdown", "触发延时截图时的默认倒计时秒数（1~10 秒），倒计时结束瞬间冻结画面", "Default countdown duration (1-10 seconds) before freezing the screen for delayed capture", "captureDelaySeconds delay countdown seconds timer yanshi daojishi miaoshu"),
    def_action!("cap-act-try", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Essential, "立即体验截图", "", false, "快速测试截图与标注", "Try Screenshot Now", "即刻拉起原生 Direct2D 截图选区与标注工具栏", "Launch native screenshot overlay immediately", "try screenshot"),
    def_toggle!("cap-bypass-fs", "capture", "screenshot", "快捷键与触发", "Trigger & Hotkeys", SettingLevel::Standard, "capture", "autoBypassFullscreen", "capture.updateSettings", "true", "全屏独占应用自动避让截图热键", "Bypass in Fullscreen Apps", "防止全屏游戏内误触截图热键", "Avoid triggering inside fullscreen games", "capture fullscreen bypass"),

    def_text!("cap-sc-pin", "capture", "screenshot", "截图界面内动作快捷键", "In-Capture Action Shortcuts", SettingLevel::Standard, "capture", "shortcutPin", "capture.updateSettings", "\"Ctrl+T\"", "截图内「贴图到屏幕」快捷键", "In-Capture Pin Shortcut", "在选区或标注状态下将当前画面贴到桌面最前（默认 Ctrl+T）", "Shortcut to pin selection during capture", "shortcutPin capture pin"),
    def_text!("cap-sc-ocr", "capture", "screenshot", "截图界面内动作快捷键", "In-Capture Action Shortcuts", SettingLevel::Standard, "capture", "shortcutOcr", "capture.updateSettings", "\"Ctrl+O\"", "截图内「提取文字 (OCR)」快捷键", "In-Capture OCR Shortcut", "在选区状态下直接识别区域内文字（默认 Ctrl+O）", "Shortcut to run OCR during capture", "shortcutOcr capture ocr"),
    def_text!("cap-sc-translate", "capture", "screenshot", "截图界面内动作快捷键", "In-Capture Action Shortcuts", SettingLevel::Standard, "capture", "shortcutTranslate", "capture.updateSettings", "\"Ctrl+Shift+T\"", "截图内「原位翻译」快捷键", "In-Capture Translate Shortcut", "在选区状态下触发截图原位翻译（默认 Ctrl+Shift+T）", "Shortcut to translate selection during capture", "shortcutTranslate capture translate"),
    def_text!("cap-sc-qrcode", "capture", "screenshot", "截图界面内动作快捷键", "In-Capture Action Shortcuts", SettingLevel::Standard, "capture", "shortcutQrCode", "capture.updateSettings", "\"Ctrl+Q\"", "截图内「识别二维码」快捷键", "In-Capture QR Code Shortcut", "识别选区内二维码与条形码（默认 Ctrl+Q）", "Shortcut to scan QR codes during capture", "shortcutQrCode capture qr"),
    def_text!("cap-sc-scroll", "capture", "screenshot", "截图界面内动作快捷键", "In-Capture Action Shortcuts", SettingLevel::Standard, "capture", "shortcutScrollCapture", "capture.updateSettings", "\"Ctrl+L\"", "截图内「滚动长截图」快捷键", "In-Capture Scrolling Capture Shortcut", "进入长网页或长聊天记录自动拼接长截图（默认 Ctrl+L）", "Shortcut to start scrolling capture", "shortcutScrollCapture long screenshot"),

    def_toggle!("cap-copy-clip", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Essential, "capture", "copyToClipboard", "capture.updateSettings", "true", "截图完成自动复制到剪贴板", "Auto-Copy to Clipboard", "确认或双击选区后立即写入系统剪贴板", "Copy captured image to clipboard on confirm", "copyToClipboard copy clipboard fuzhi"),
    def_toggle!("cap-copy-drop-file", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Advanced, "capture", "copyAsDropFile", "capture.updateSettings", "false", "复制截图时同时附带图片文件格式 (CF_HDROP)", "Also Copy as Image File (CF_HDROP)", "开启后可直接 Ctrl+V 粘贴到桌面或文件夹；默认关闭以确保微信、浏览器与富文本编辑器最高粘贴兼容性", "Allow pasting screenshots directly into Explorer folders; off by default for maximum paste compatibility in chat apps & web editors", "copyAsDropFile hdrop file paste jianqieban zhantie"),
    def_toggle!("cap-save-file", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Essential, "capture", "saveToFile", "capture.updateSettings", "true", "同时自动保存到本地文件夹", "Auto-Save to Disk", "每次确认截图时自动按时间戳落盘一份图片", "Automatically save every capture to folder", "saveToFile auto save baocun"),
    def_path!("cap-save-dir", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Essential, "capture", "saveDirectory", "capture.updateSettings", "打开目录", "截图默认保存目录", "Screenshot Save Directory", "自动保存与快捷保存图片的默认目标文件夹", "Target folder for saved screenshots", "saveDirectory folder path mulu"),
    def_text!("cap-filename-tmpl", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Standard, "capture", "filenameTemplate", "capture.updateSettings", "\"Tools3000_{datetime}\"", "自动保存文件名模板", "Auto-Save Filename Template", "自定义截图自动落盘与快捷保存的文件名规则，支持 {datetime}、{date}、{time}、{app}、{window}、{seq} 占位符", "Customize auto-saved screenshot filenames using {datetime}, {date}, {time}, {app}, {window}, and {seq} tokens", "filenameTemplate filename template naming pattern wenjianming moban zidongbaocun"),
    def_text!("cap-saveas-tmpl", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Standard, "capture", "saveAsFilenameTemplate", "capture.updateSettings", "\"Tools3000_{datetime}\"", "另存为默认文件名模板", "Save-As Default Filename Template", "截图、长截图与无备注贴图点击另存为时的默认命名规则（默认含时间戳防覆盖，支持 {datetime}、{date}、{time}、{app}、{window}、{seq}，留空沿用自动保存模板）", "Default filename template for Save As dialogs across screenshots, scrolling captures, and untitled pins (includes timestamp by default; leave blank to inherit auto-save template)", "saveAsFilenameTemplate save as filename template timestamp lingcunwei wenjianming"),
    def_toggle!("cap-scroll-auto", "capture", "screenshot", "选区与交互行为", "Selection & Behavior", SettingLevel::Standard, "capture", "scrollAutoStart", "capture.updateSettings", "true", "长截图进入后自动向下滚动", "Auto-Scroll on Scrolling Capture Start", "开启后点长截图立即自动滚轮采集；关闭则默认进入手动模式，配合滚轮或方向键平移抓帧（适合地图、Figma 与 CAD）", "Automatically send wheel scrolls when starting vertical scrolling capture; turn off to start in manual wheel/arrow-key mode for maps, Figma, and CAD", "scrollAutoStart long capture manual arrow key changjietu"),
    def_toggle!("cap-persist-history", "capture", "screenshot", "保存与输出策略", "Output & Save Policy", SettingLevel::Standard, "capture", "persistHistory", "capture.updateSettings", "true", "重启后保留截图历史", "Persist Capture History Across Restarts", "本地内部缓存近期截图历史（上限 120MB），退出或重启仍可找回并一键贴图；关闭后立即清理磁盘缓存且退出不留痕（若自动复制与自动保存均关闭，常规确认截图不记入历史）", "Cache recent capture history locally (up to 120 MB) across restarts for one-click re-pinning; turning off clears cached files immediately with zero disk trace (plain confirms are not recorded when both Auto-Copy and Auto-Save are off)", "persistHistory history capture restart chongqi jietulishi"),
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
    def_toggle!("cap-crosshair", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "showCrosshair", "capture.updateSettings", "false", "显示像素放大镜与十字准星", "Show Magnifier & Crosshair", "辅助逐像素对齐与 HEX/RGB 取色", "Show pixel loupe and crosshair", "crosshair magnifier color picker"),
    def_toggle!("cap-cursor", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "includeCursor", "capture.updateSettings", "false", "截图中包含鼠标指针", "Include Mouse Cursor", "在最终截图画面中保留当前鼠标光标", "Include cursor in captured image", "cursor pointer"),
    def_toggle!("cap-hints", "capture", "screenshot", "选区捕捉与视觉辅助", "Selection & Visual Guides", SettingLevel::Standard, "capture", "showShortcutHints", "capture.updateSettings", "true", "截图界面底部快捷键提示条", "Show Shortcut Hints", "在选区界面温和展示常用快捷键提示", "Display inline shortcut hints", "shortcut hints"),

    def_toggle!("cap-beauty-en", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellEnabled", "capture.updateSettings", "false", "启用截图美化分享外壳", "Enable Beauty Shell", "为分享截图自动添加圆角阴影、渐变背景或 macOS 窗框", "Wrap screenshots with rounded shadow & gradient background", "beauty shell macos share meihua"),
    def_choice!("cap-beauty-style", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellStyle", "capture.updateSettings", "\"canvas\"", BEAUTY_STYLE_CHOICES, "美化外壳样式", "Shell Style", "纯渐变画布或拟真窗口标题栏外壳", "Canvas or macOS window frame", "beauty style")
        .with_dep("cap-beauty-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图美化分享外壳", "Enable Screenshot Beauty Shell first"),
    def_choice!("cap-beauty-mactheme", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellMacTheme", "capture.updateSettings", "\"auto\"", BEAUTY_MAC_THEME_CHOICES, "macOS 标题栏明暗主题", "macOS Titlebar Theme", "自动适配截图亮度或固定浅色/深色红绿灯标题栏", "Auto, light, or dark macOS window chrome", "beauty macos theme")
        .with_dep("cap-beauty-style", DepCondition::Equals("macos_window"), DepUnmetBehavior::Hide, "仅在 macOS 窗框样式下生效", "Only active with macOS Window style"),
    def_choice!("cap-beauty-theme", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellTheme", "capture.updateSettings", "\"sunrise_coral\"", BEAUTY_THEME_CHOICES, "默认渐变背景预设", "Default Backdrop Preset", "8 套精调渐变画布背景质感", "Choose from 8 curated gradient backdrops", "beauty theme backdrop gradient")
        .with_dep("cap-beauty-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图美化分享外壳", "Enable Screenshot Beauty Shell first"),
    def_choice!("cap-beauty-pad", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellPadding", "capture.updateSettings", "-1", BEAUTY_PAD_CHOICES, "外边距留白", "Outer Padding", "智能自动按截图尺寸留白，或固定 12~64 px 画布外边距", "Auto or fixed canvas outer padding", "beauty padding")
        .with_dep("cap-beauty-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图美化分享外壳", "Enable Screenshot Beauty Shell first"),
    def_int!("cap-beauty-rad", "capture", "screenshot", "截图美化分享外壳", "Beauty Share Shell", SettingLevel::Standard, "capture", "beautyShellRadius", "capture.updateSettings", "12", 0, 32, 4, "px", "内容圆角半径", "Corner Radius", "内嵌截图内容的圆角弧度", "Screenshot corner radius", "beauty radius")
        .with_dep("cap-beauty-en", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图美化分享外壳", "Enable Screenshot Beauty Shell first"),

    // Tab 2: pin_region
    def_hotkey!("cap-hk-pin-paste", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Essential, "Pin Paste", "剪贴板直接贴图", "Pin Clipboard", "将剪贴板中的图片或文字直接贴在屏幕最前方", "Pin clipboard image or text onto screen", "pin paste f3 tietu"),
    def_hotkey!("cap-hk-pin-toggle", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Standard, "Pin Toggle", "切换贴图鼠标穿透 / 冻结", "Toggle Pin Click-Through", "一键让贴图开启或取消鼠标点击穿透，边照抄边操作下层窗口", "Toggle click-through mode on active pins", "pin toggle passthrough"),
    def_hotkey!("cap-hk-pin-hide", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Standard, "Pin Hide All", "一键隐藏/恢复全部贴图", "Hide / Show All Pins", "临时隐藏屏幕全部贴图，再次按下原位恢复", "Toggle visibility of all pinned windows", "pin hide all"),
    def_hotkey!("cap-hk-pin-arrange", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Advanced, "Pin Arrange", "智能整齐排列贴图", "Arrange Pins", "按网格自动整理散落的多张贴图", "Auto-arrange all pinned images", "pin arrange"),
    def_hotkey!("cap-hk-pin-undo", "capture", "pin_region", "贴图全局快捷键", "Pin Global Shortcuts", SettingLevel::Standard, "Pin Undo Close", "恢复最近关闭的贴图", "Restore Last Closed Pin", "误关桌面贴图后一键按原坐标找回（默认 Shift+F3）", "Restore the most recently closed pin back to its original position (default Shift+F3)", "pin undo close restore huifu wuguan tietu shift f3"),
    def_toggle!("cap-pin-livetext", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Essential, "ocr", "liveTextOnPin", "ocr.updateSettings", "true", "贴图原位实况文本选字 (Live Text)", "Live Text Selection on Pins", "开启后贴图自动静默识字可直接划选；关闭后彻底零自动 OCR 与零模型加载，仅手动点识字按钮时按需启动", "Auto-detect text on pins for direct selection; when off, zero background OCR or model loading until manually triggered", "liveText pin ocr xuanzi"),
    def_choice!("cap-pin-mode", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinInteractionMode", "capture.updateSettings", "\"text_first\"", PIN_INTERACT_CHOICES, "贴图左键交互优先模式", "Pin Interaction Mode", "选字优先（边缘拖拽移动）或整图拖动优先", "Choose text selection first or window drag first", "pin interaction mode"),
    def_toggle!("cap-pin-border", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinShowBorder", "capture.updateSettings", "true", "显示贴图分组流光边框", "Show Pin Group Border", "按所属分组配色在贴图边缘渲染识别边框", "Render subtle color border by pin group", "pin border"),
    def_choice!("cap-pin-bstyle", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Advanced, "capture", "pinBorderStyle", "capture.updateSettings", "\"soft_glow\"", PIN_BORDER_CHOICES, "贴图边框视觉风格", "Pin Border Style", "柔和流光、鲜亮边框或纯立体投影", "Border rendering style", "pin border style")
        .with_dep("cap-pin-border", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启贴图分组流光边框", "Enable Pin Group Glow Border first"),
    def_toggle!("cap-pin-shadow", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinShowShadow", "capture.updateSettings", "true", "贴图显示悬浮阴影", "Show Pin Drop Shadow", "为桌面贴图绘制柔和悬浮阴影；关闭后可纯平面无影并排对比（亦可在单张贴图右键切换）", "Draw a soft drop shadow for desktop pins; disable for flat shadowless side-by-side comparison (also toggleable via pin right-click menu)", "pinShowShadow shadow pin tietu yinying"),
    def_toggle!("cap-restore-pins", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "restorePinsOnStartup", "capture.updateSettings", "true", "重启后自动恢复桌面贴图", "Restore Desktop Pins on Startup", "自动本地保存桌面上的所有贴图（含图像、透明图、文本与动图及分组状态），重启应用后原位无感恢复", "Automatically save desktop pins (images, transparent PNGs, text, GIFs, and groups) locally and restore them seamlessly on restart", "restorePinsOnStartup restore pin persist session restart chongqi huifu tietu"),
    def_choice!("cap-pin-dbl", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Standard, "capture", "pinDoubleClickAction", "capture.updateSettings", "\"edit\"", PIN_DBLCLICK_CHOICES, "双击贴图动作", "Double-Click Pin Action", "双击贴图时进入标注编辑、折叠缩略或直接关闭", "Action on double-clicking a pin", "pin double click"),
    def_choice!("cap-pin-mid", "capture", "pin_region", "贴图选字与交互", "Pin Live Text & Behavior", SettingLevel::Advanced, "capture", "pinMiddleClickAction", "capture.updateSettings", "\"reset_scale\"", PIN_MIDCLICK_CHOICES, "中键点击贴图动作", "Middle-Click Pin Action", "鼠标中键点击贴图时的快捷动作", "Action on middle-clicking a pin", "pin middle click"),
    def_toggle!("cap-pin-tb-ann", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Advanced, "capture", "pinToolbarShowAnnotate", "capture.updateSettings", "true", "悬停工具栏显示「标注」按钮", "Show Annotate Button", "贴图工具栏直出二次标注入口", "Show annotate button on pin toolbar", "pin toolbar annotate"),
    def_toggle!("cap-pin-tb-ocr", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Advanced, "capture", "pinToolbarShowOcr", "capture.updateSettings", "true", "悬停工具栏显示「OCR 识字」按钮", "Show OCR Button", "贴图工具栏直出全文识别入口", "Show OCR button on pin toolbar", "pin toolbar ocr"),
    def_toggle!("cap-pin-tb-tr", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Advanced, "capture", "pinToolbarShowTranslate", "capture.updateSettings", "true", "悬停工具栏显示「原位翻译」按钮", "Show Translate Button", "贴图工具栏直出译图覆盖入口", "Show translate button on pin toolbar", "pin toolbar translate"),
    def_toggle!("cap-ctx-pin", "capture", "pin_region", "悬停工具栏与右键菜单", "Toolbar & Shell Integration", SettingLevel::Standard, "capture", "contextMenuPinImage", "capture.updateSettings", "false", "资源管理器图片右键「贴到屏幕」", "Explorer Right-Click Pin Image", "在文件管理器右键图片文件即可直接贴图置顶", "Add Pin to Screen to Explorer image menu", "context menu pin"),
    def_choice!("cap-reg-key", "capture", "pin_region", "历史选区轮换", "Region History Cycling", SettingLevel::Advanced, "capture", "regionHistoryKey", "capture.updateSettings", "\"R\"", REGION_KEY_CHOICES, "截图时轮换历史选区按键", "Cycle Saved Regions Key", "截图状态按下此键快速切换历次框选区域", "Key to cycle through saved capture regions", "region history key"),
    def_int!("cap-reg-limit", "capture", "pin_region", "历史选区轮换", "Region History Cycling", SettingLevel::Advanced, "capture", "regionHistoryLimit", "capture.updateSettings", "10", 0, 50, 5, "", "自动记忆历史选区上限", "Max Recent Regions", "设为 0 仅保留手动置顶选区", "Number of recent regions to retain", "region history limit"),

    // Tab 3: recording（顶部录屏工作台已提供 3 模式直接开录，彻底去重冗余动作行）
    def_hotkey!("rec-hk-main", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Essential, "Record", "区域录屏快捷键", "Record Shortcut", "呼出录屏选区与参数悬浮栏", "Start/stop region screen recording", "record shortcut luping"),
    def_hotkey!("rec-hk-fs", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "Quick Fullscreen Record", "一键全屏速录快捷键", "Quick Fullscreen Record", "无需选区直接录制主屏，再按立即停止保存", "Instant fullscreen recording toggle", "fullscreen record"),
    def_hotkey!("rec-hk-pause", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "Record Pause", "录制暂停/继续快捷键", "Pause / Resume Record", "录屏过程中随时暂停与继续拼接", "Pause or resume active recording", "record pause"),
    def_hotkey!("rec-hk-snap", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Advanced, "Record Snapshot", "录屏途中无损抓帧快捷键", "Recording Snapshot Shortcut", "录制视频的同时即时抓取高清静态图片", "Capture still frame while recording", "record snapshot frame"),
    def_path!("rec-save-dir", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Essential, "recording", "saveDirectory", "recording.updateSettings", "打开目录", "录屏文件保存目录", "Recording Save Directory", "录像 MP4 / GIF / WebM 文件输出目录", "Output folder for recorded videos", "recording saveDirectory"),
    def_choice!("rec-format", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Essential, "recording", "format", "recording.updateSettings", "\"mp4_h264\"", REC_FORMAT_CHOICES, "录像编码格式", "Video Format", "H.264 兼容性最佳，H.265 体积更小，GIF 适合短演示", "Container and codec format", "recording format mp4 gif webm"),
    def_int!("rec-fps", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "recording", "fps", "recording.updateSettings", "30", 15, 60, 15, "FPS", "目标录制帧率", "Target Frame Rate", "演示推荐 30 FPS，流畅动效推荐 60 FPS", "Video frame rate", "recording fps"),
    def_int!("rec-bitrate", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Advanced, "recording", "bitrate", "recording.updateSettings", "8", 4, 32, 4, "Mbps", "视频编码码率", "Video Bitrate", "高分辨率屏幕建议 8~16 Mbps", "Video encoding bitrate", "recording bitrate")
        .with_dep("rec-format", DepCondition::NotEquals("gif"), DepUnmetBehavior::Hide, "GIF 动图格式无需设置视频码率", "GIF format does not use video bitrate"),
    def_choice!("rec-countdown", "capture", "recording", "录屏快捷键与编码", "Recording Shortcuts & Encoding", SettingLevel::Standard, "recording", "countdownSeconds", "recording.updateSettings", "3", REC_COUNTDOWN_CHOICES, "开录前倒计时", "Countdown Seconds", "0 表示立刻开始录制（可选 0 / 3 / 5 / 10 秒）", "Pre-recording countdown (0, 3, 5, or 10 seconds)", "countdown"),
    def_choice!("rec-gif-loop", "capture", "recording", "GIF 动图选项", "GIF Options", SettingLevel::Standard, "recording", "gifLoopCount", "recording.updateSettings", "0", GIF_LOOP_CHOICES, "GIF 循环播放策略", "GIF Loop Behavior", "默认无限循环播放，或设为仅播一次", "Loop GIF forever or play once", "gif loop count")
        .with_dep("rec-format", DepCondition::Equals("gif"), DepUnmetBehavior::Hide, "仅在录像编码格式设为 GIF 时生效", "Only active when recording format is GIF"),
    def_toggle!("rec-gif-prog", "capture", "recording", "GIF 动图选项", "GIF Options", SettingLevel::Standard, "recording", "gifShowProgressBar", "recording.updateSettings", "false", "GIF 底部嵌入播放进度条", "Show GIF Progress Bar", "在录制的 GIF 底部叠加纤细进度条方便观众掌握演示节奏", "Render sleek progress bar at bottom of GIF", "gif progress bar")
        .with_dep("rec-format", DepCondition::Equals("gif"), DepUnmetBehavior::Hide, "仅在录像编码格式设为 GIF 时生效", "Only active when recording format is GIF"),
    def_toggle!("rec-sys-audio", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Essential, "recording", "captureSystemAudio", "recording.updateSettings", "true", "录制电脑系统声音 (WASAPI Loopback)", "Capture System Audio", "同步录下扬声器播放的声音", "Record desktop system audio", "system audio")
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
    def_toggle!("rec-hide-ind", "capture", "recording", "双路音频与纯净桌面", "Audio & Clean Desktop", SettingLevel::Advanced, "recording", "hideIndicatorInCapture", "recording.updateSettings", "true", "录屏画面自动隐身控制浮条", "Hide Indicator From Video", "录屏计时悬浮条仅你自己可见，不进入最终视频", "Exclude recording toolbar from video", "hide indicator"),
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
    def_choice!("stu-wm-mode", "capture", "studio", "截图企业溯源与品牌水印", "Screenshot Watermark Policy", SettingLevel::Standard, "capture", "watermarkMode", "capture.updateSettings", "2", WATERMARK_MODE_CHOICES, "截图水印形态", "Watermark Mode", "图片徽标 (0)、角落文字 (1) 或全图斜向平铺 (2)", "Logo image, corner text, or tiled", "watermark mode")
        .with_dep("stu-wm-cap", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图水印", "Enable Screenshot Watermark first")
        .with_lock("watermarkPolicyForced"),
    def_choice!("stu-wm-anchor", "capture", "studio", "截图企业溯源与品牌水印", "Screenshot Watermark Policy", SettingLevel::Standard, "capture", "watermarkAnchor", "capture.updateSettings", "3", WATERMARK_CAP_ANCHOR_CHOICES, "截图水印锚点位置", "Watermark Anchor", "选择单点图片或文字角标的停靠角落或正中", "Anchor corner for single-badge watermark", "watermark anchor")
        .with_dep("stu-wm-cap", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图水印", "Enable Screenshot Watermark first")
        .with_lock("watermarkPolicyForced"),
    def_text!("stu-wm-text", "capture", "studio", "截图企业溯源与品牌水印", "Screenshot Watermark Policy", SettingLevel::Standard, "capture", "watermarkText", "capture.updateSettings", "\"{user} · {host} · {date} {time}\"", "截图水印文字模板", "Watermark Text Template", "支持动态变量：{user} {host} {ip} {date} {time}", "Supports {user} {host} {ip} {date} {time}", "watermark text template")
        .with_dep("stu-wm-cap", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图水印", "Enable Screenshot Watermark first")
        .with_lock("watermarkPolicyForced"),
    def_float!("stu-wm-scale", "capture", "studio", "截图企业溯源与品牌水印", "Screenshot Watermark Policy", SettingLevel::Standard, "capture", "watermarkScale", "capture.updateSettings", "1.0", 35, 280, 10, "%", "截图水印缩放比例", "Watermark Scale", "按基准比例调节水印大小（0.35x ~ 2.80x）", "Scale multiplier for screenshot watermark", "watermark scale")
        .with_dep("stu-wm-cap", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图水印", "Enable Screenshot Watermark first")
        .with_lock("watermarkPolicyForced"),
    def_float!("stu-wm-opa", "capture", "studio", "截图企业溯源与品牌水印", "Screenshot Watermark Policy", SettingLevel::Standard, "capture", "watermarkOpacity", "capture.updateSettings", "0.16", 3, 100, 4, "%", "截图水印不透明度", "Watermark Opacity", "调节水印醒目程度（0.03 ~ 1.00，建议 12%~32%）", "Watermark opacity (0.03 to 1.00)", "watermark opacity")
        .with_dep("stu-wm-cap", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用截图水印", "Enable Screenshot Watermark first")
        .with_lock("watermarkPolicyForced"),

    def_toggle!("stu-wm-rec", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkEnabled", "recording.updateSettings", "false", "启用演播室视频水印", "Enable Video Watermark", "为录制的演播室视频叠加品牌图片或文字水印", "Apply watermark to studio recordings", "studio watermark"),
    def_choice!("stu-wm-rec-mode", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkMode", "recording.updateSettings", "0", WATERMARK_MODE_CHOICES, "视频水印形态", "Video Watermark Mode", "图片徽标 (0)、角落文字 (1) 或全图斜向平铺 (2)", "Logo image, corner text, or tiled", "studio watermark mode")
        .with_dep("stu-wm-rec", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用演播室视频水印", "Enable Studio Video Watermark first"),
    def_choice!("stu-wm-rec-anchor", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkAnchor", "recording.updateSettings", "3", WATERMARK_ANCHOR_CHOICES, "视频水印锚点位置", "Video Watermark Anchor", "选择演播室单点水印停靠位置或舞台自由定位", "Anchor corner for studio video watermark", "studio watermark anchor")
        .with_dep("stu-wm-rec", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用演播室视频水印", "Enable Studio Video Watermark first"),
    def_text!("stu-wm-rec-text", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkText", "recording.updateSettings", "\"{user} · {date}\"", "视频水印文字模板", "Video Watermark Text Template", "支持动态变量：{user} {host} {ip} {date} {time}", "Supports {user} {host} {ip} {date} {time}", "studio watermark text")
        .with_dep("stu-wm-rec", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用演播室视频水印", "Enable Studio Video Watermark first"),
    def_float!("stu-wm-rec-scale", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkScale", "recording.updateSettings", "1.0", 35, 280, 10, "%", "视频水印缩放比例", "Video Watermark Scale", "按基准比例调节视频水印大小（0.35x ~ 2.80x）", "Scale multiplier for video watermark", "studio watermark scale")
        .with_dep("stu-wm-rec", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用演播室视频水印", "Enable Studio Video Watermark first"),
    def_float!("stu-wm-rec-opa", "capture", "studio", "演播室视频品牌水印", "Studio Video Watermark", SettingLevel::Standard, "recording", "studioWatermarkOpacity", "recording.updateSettings", "0.88", 3, 100, 4, "%", "视频水印不透明度", "Video Watermark Opacity", "调节视频水印透明度（0.03 ~ 1.00，默认 88%）", "Opacity for studio video watermark", "studio watermark opacity")
        .with_dep("stu-wm-rec", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用演播室视频水印", "Enable Studio Video Watermark first"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 文本识别与翻译 (ocr) — 3 页签全量真实 RPC (ocr.* + translate.*)
    // ═══════════════════════════════════════════════════════════════════════════
    def_hotkey!("ocr-hk-main", "ocr", "recognize", "文字识别 (OCR) 核心设置", "OCR Core Settings", SettingLevel::Essential, "OCR", "截屏文字识别快捷键", "OCR Capture Shortcut", "框选屏幕任意区域毫秒识别中英文、代码与表格", "Capture screen area for instant OCR", "ocr shortcut shibie"),
    def_choice!("ocr-engine", "ocr", "recognize", "文字识别 (OCR) 核心设置", "OCR Core Settings", SettingLevel::Essential, "ocr", "engine", "ocr.updateSettings", "\"auto\"", OCR_ENGINE_CHOICES, "OCR 识别引擎", "OCR Engine", "自动优先使用离线高精度 PP-OCRv6，未下载时自动降级系统 OCR", "Prefer offline PP-OCRv6 with Windows OCR fallback", "ocr engine ppocr windows"),
    def_choice!("ocr-win-lang", "ocr", "recognize", "文字识别 (OCR) 核心设置", "OCR Core Settings", SettingLevel::Standard, "ocr", "language", "ocr.updateSettings", "\"auto\"", OCR_WIN_LANG_CHOICES, "Windows 内置 OCR 识别语种", "Windows OCR Language", "使用 Windows 系统 OCR 引擎时优先匹配的语言包", "Preferred language pack for Windows built-in OCR", "ocr language windows")
        .with_dep("ocr-engine", DepCondition::NotEquals("paddle"), DepUnmetBehavior::Hide, "仅在使用 Windows 系统 OCR 时生效", "Only active when using Windows built-in OCR"),
    def_choice!("ocr-pres", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Standard, "ocr", "capturePresentation", "ocr.updateSettings", "\"workbench\"", OCR_PRES_CHOICES, "识别结果展示形态", "OCR Result Presentation", "选择工作台窗口、轻悬浮窗、贴图选字或静默直写剪贴板（截图工具栏中按住 Shift 点击 OCR 按钮亦可单次静默识字复制）", "How OCR results are displayed (hold Shift and click OCR on the capture toolbar for one-shot silent copy)", "ocr presentation workbench silent shift"),
    def_choice!("ocr-inplace-style", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Advanced, "ocr", "inPlaceCanvasStyle", "ocr.updateSettings", "\"overlay\"", OCR_INPLACE_STYLE_CHOICES, "原位视图画布风格", "In-Place Canvas Style", "保留原图底色叠层或切换纯净白底清晰排版", "Overlay on original screenshot or clean canvas", "inPlaceCanvasStyle overlay clean")
        .with_dep("ocr-pres", DepCondition::NotEquals("silent_copy"), DepUnmetBehavior::Hide, "静默直写剪贴板模式不展示画布", "Silent copy mode does not display a canvas"),
    def_toggle!("ocr-copy", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Essential, "ocr", "copyResult", "ocr.updateSettings", "true", "识别完成后自动复制全文", "Auto-Copy OCR Result", "识别结果立刻写入系统剪贴板随时粘贴", "Automatically copy recognized text", "ocr copy result"),
    def_choice!("ocr-line-break-mode", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Standard, "ocr", "lineBreakMode", "ocr.updateSettings", "\"preserve\"", OCR_LINE_BREAK_MODE_CHOICES, "OCR 默认换行处理", "Default OCR Line Breaks", "控制静默提取、自动复制及结果页复制时的换行处理：保留原行、智能合并同一段落断行，或全部合并为单行", "Controls line breaks on OCR copy: keep original lines, smartly merge wrapped paragraphs, or join into a single line", "ocr lineBreakMode paragraph merge single line huanhang duanluo"),
    def_toggle!("ocr-livetext", "ocr", "recognize", "识文后行为与贴图选字", "Post-OCR Output", SettingLevel::Standard, "ocr", "liveTextOnPin", "ocr.updateSettings", "true", "贴图支持原位划词选字", "Live Text on Pins", "贴图后无需二次操作即可直接划选图片内文字", "Select text directly on pinned images", "liveText pin"),
    def_toggle!("ocr-vlm-enable", "ocr", "recognize", "多模态 AI 识图 (VLM)", "Multimodal Vision OCR (VLM)", SettingLevel::Standard, "translate", "vlmOcrEnabled", "translate.updateSettings", "false", "启用多模态大模型识图（公式 / 复杂表格 / 手写 / 竖排）", "Enable Multimodal VLM OCR (Formulas / Tables / Handwriting)", "0 安装包体积膨胀，直接复用已在「翻译」页配置好的 AI 端点与密钥，显著提升数学公式、复杂表格与手写体识别率", "Zero installer bloat; reuses your configured AI translation endpoint & key for LaTeX formulas, complex tables, handwriting & vertical text", "vlm ocr vision multimodal formula latex handwriting shitu gongshi"),
    def_text!("ocr-vlm-model", "ocr", "recognize", "多模态 AI 识图 (VLM)", "Multimodal Vision OCR (VLM)", SettingLevel::Standard, "translate", "vlmOcrModel", "translate.updateSettings", "\"\"", "VLM 多模态视觉模型名称", "VLM Vision Model Name", "留空自动复用当前 AI 翻译模型；也可单独指定支持视觉输入的模型（如 gpt-4o-mini / claude-sonnet-4-20250514 / gemini-2.5-flash）", "Leave empty to reuse the configured AI model, or specify a vision-capable model (e.g. gpt-4o-mini / claude-sonnet-4-20250514)", "vlmOcrModel vision model gpt-4o claude gemini")
        .with_dep("ocr-vlm-enable", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先启用多模态大模型识图 (VLM)", "Enable Multimodal VLM OCR first"),

    def_hotkey!("tr-hk-open-win", "ocr", "translate", "划词与截屏翻译", "Selection & Capture Translate", SettingLevel::Essential, "Open Translator", "打开独立翻译窗口快捷键", "Open Translator Window Shortcut", "一键呼出独立多引擎对照翻译工作台，支持词典查词、剪贴板自动监听与生词本（默认 Alt+Shift+T）", "Open standalone multi-engine translator window with dictionary, clipboard watch & vocab book (default Alt+Shift+T)", "open translator window standalone fanyi chuangkou alt+shift+t"),
    def_hotkey!("tr-hk-quick", "ocr", "translate", "划词与截屏翻译", "Selection & Capture Translate", SettingLevel::Essential, "Translate Selection", "划词 / 剪贴板翻译快捷键", "Translate Selection Shortcut", "选中任意文字一键呼出译文或翻译剪贴板文本", "Translate selected text or clipboard", "translate selection shortcut fanyi"),
    def_hotkey!("tr-hk-inplace", "ocr", "translate", "划词与截屏翻译", "Selection & Capture Translate", SettingLevel::Standard, "Translate In-Place", "无弹窗原位翻译替换选中文本", "Silent In-Place Translate", "选中任意输入框/编辑器中的文字后按下，直接翻译并原位替换选中文本（不弹窗）", "Translate selected text and replace it directly in place", "translate inplace replace selection fanyi"),
    def_hotkey!("tr-hk-zh-convert", "ocr", "translate", "划词与截屏翻译", "Selection & Capture Translate", SettingLevel::Standard, "Convert Chinese Script", "划词简繁互转快捷键（离线原位替换）", "Offline Chinese Script Convert Shortcut", "选中中文后按下即可基于内置 OpenCC 词库 0ms 离线简繁互转并原位替换；默认留空以免与原位翻译冲突，可按需自由绑定并保存至个人配置", "Convert selected Chinese text between Simplified and Traditional offline via OpenCC; unassigned by default to avoid conflicts", "zh convert chinese simplified traditional opencc jianfan fantizi jiantizi"),
    def_choice!("tr-zh-convert-profile", "ocr", "translate", "划词与截屏翻译", "Selection & Capture Translate", SettingLevel::Standard, "translate", "zhConvertProfile", "translate.updateSettings", "\"standard\"", crate::catalog::TR_ZH_CONVERT_PROFILE_CHOICES, "离线简繁转换词库标准 (OpenCC)", "Chinese Script Conversion Standard (OpenCC)", "选择离线简繁互转的字形与地区惯用词标准（支持 OpenCC 标准、台湾正体、台湾惯用词与香港繁体）", "Choose OpenCC dictionary standard for offline Simplified/Traditional conversion", "zhConvertProfile opencc s2t s2tw s2twp s2hk taiwan hongkong jianfan"),
    def_toggle!("tr-sel-icon", "ocr", "translate", "划词与输入体验增强", "Selection & Input Enhancements", SettingLevel::Standard, "translate", "selectionIconEnabled", "translate.updateSettings", "false", "划词后自动浮现小翻译图标", "Show Floating Translate Icon on Selection", "鼠标拖拽选中任意文本后在光标旁轻柔浮现小图标，点击即刻翻译（默认关闭，免打扰阅读）", "Show a subtle translate trigger icon beside text selections; click to translate (off by default)", "selectionIconEnabled selection icon float huaci tubiao"),
    def_text!("tr-sel-blacklist", "ocr", "translate", "划词与输入体验增强", "Selection & Input Enhancements", SettingLevel::Standard, "translate", "selectionIconBlacklist", "translate.updateSettings", "\"\"", "划词浮标进程黑名单", "Selection Icon Process Blacklist", "以逗号或分号分隔进程名（如 Code.exe, mstsc.exe），命中时自动静默不弹划词图标", "Comma or semicolon separated process names (e.g. Code.exe, mstsc.exe) where the floating icon stays hidden", "selectionIconBlacklist blacklist exclude process heimingdan")
        .with_dep("tr-sel-icon", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启「划词后自动浮现小翻译图标」", "Enable floating translate icon on selection first"),
    def_toggle!("tr-triple-space", "ocr", "translate", "划词与输入体验增强", "Selection & Input Enhancements", SettingLevel::Standard, "translate", "tripleSpaceTranslateEnabled", "translate.updateSettings", "false", "输入框连按三下空格就地翻译替换", "Triple-Space In-Place Translate", "在聊天框或文档输入后快速连按三下空格（600ms 内），自动将当前句翻译为目标语并就地替换；自动避让密码框与终端防误触（默认关闭）", "Press Space three times rapidly (within 600ms) inside editable text fields to translate and replace in place; automatically skips password boxes & terminals (off by default)", "tripleSpaceTranslateEnabled triple space inplace sanxia kongge fanyi"),
    def_choice!("tr-provider", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Standard, "translate", "provider", "translate.updateSettings", "\"openai_compatible\"", TR_PROVIDER_CHOICES, "默认翻译服务通道", "Default Translation Provider", "支持免费聚合双源、OpenAI 兼容接口（含免费 Index-Translate）、DeepL 与 Anthropic Claude 原生通道", "Choose Auto Free, OpenAI Compatible, DeepL, or native Anthropic Claude", "translate provider auto_free openai_compatible deepl claude tongdao"),
    def_text!("tr-claude-url", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Standard, "translate", "claudeBaseUrl", "translate.updateSettings", "\"https://api.anthropic.com/v1\"", "Claude 接口地址 (Base URL)", "Claude API Base URL", "默认官方地址 https://api.anthropic.com/v1，也支持中转或企业私有代理", "Defaults to https://api.anthropic.com/v1 or your compatible Anthropic proxy", "claudeBaseUrl claude anthropic url endpoint")
        .with_dep("tr-provider", DepCondition::Equals("claude"), DepUnmetBehavior::Hide, "仅在选用 Anthropic Claude 通道时生效", "Only active when Anthropic Claude provider is selected"),
    def_text!("tr-claude-model", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Standard, "translate", "claudeModel", "translate.updateSettings", "\"claude-3-5-haiku-latest\"", "Claude 模型名称", "Claude Model Name", "推荐 claude-3-5-haiku-latest（极速低延迟）或 claude-sonnet-4-20250514（高精长文）", "Recommended: claude-3-5-haiku-latest (fast) or claude-sonnet-4-20250514 (high quality)", "claudeModel claude haiku sonnet model")
        .with_dep("tr-provider", DepCondition::Equals("claude"), DepUnmetBehavior::Hide, "仅在选用 Anthropic Claude 通道时生效", "Only active when Anthropic Claude provider is selected"),
    def_text!("tr-claude-key", "ocr", "translate", "互译目标语言与通道", "Translation Languages & Channel", SettingLevel::Standard, "translate", "claudeApiKey", "translate.updateSettings", "\"\"", "Claude API Key（本机 DPAPI 加密）", "Claude API Key (DPAPI Encrypted)", "仅加密保存于本机 Windows DPAPI，支持留空保持已存密钥不变", "Stored locally with Windows DPAPI encryption; leave empty to keep saved key", "claudeApiKey claude key anthropic secret")
        .with_dep("tr-provider", DepCondition::Equals("claude"), DepUnmetBehavior::Hide, "仅在选用 Anthropic Claude 通道时生效", "Only active when Anthropic Claude provider is selected"),
    def_choice!("tr-prompt-preset", "ocr", "translate", "AI 翻译风格与专业术语表", "AI Style & Custom Glossary", SettingLevel::Standard, "translate", "promptPreset", "translate.updateSettings", "\"accurate\"", TR_PROMPT_PRESET_CHOICES, "AI 翻译场景风格预设", "AI Translation Style Preset", "控制 AI 通道（Index-Translate / OpenAI / Claude）的译文语气、专业度与改写风格", "Control tone and specialization for AI translation channels", "promptPreset style accurate academic natural code polish custom fengge"),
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
    def_toggle!("clip-dedup", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "dedupEnabled", "clipboard.updateSettings", "true", "自动去重并置顶最新复制", "Auto-Deduplicate & Promote Latest Copy", "重复复制相同文本（忽略首尾空白与网页富文本差异）或划词工具短时二次清洗写回时，自动合并去重并置顶至第一顺位", "Merge duplicate text (ignoring edge whitespace/HTML differences) and rapid cleanup rewrites from selection tools, promoting to the top", "dedupEnabled dedup duplicate top quchong zhiding"),
    def_toggle!("clip-promote-paste", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "promoteOnPaste", "clipboard.updateSettings", "false", "从历史面板粘贴后置顶该项", "Promote Item on Paste", "在历史剪贴板选中旧记录粘贴后，自动将其更新至最新顺位方便连续复用", "Move older clipboard entry to the top after pasting from history for easy reuse", "promoteOnPaste promote paste top zhiding fuyong"),
    def_toggle!("clip-keep-drag", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Advanced, "clipboard", "keepOpenAfterDrag", "clipboard.updateSettings", "true", "拖拽移动面板后保持打开", "Keep Open After Drag", "拖动面板微调位置后不因焦点抖动误关闭", "Prevent closing after dragging clipboard window", "keepOpenAfterDrag"),
    def_toggle!("clip-single-click", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "singleClickPaste", "clipboard.updateSettings", "false", "单击条目直接粘贴（免双击）", "Single-Click to Paste", "开启后鼠标单击列表条目即刻粘贴", "Paste immediately on single click", "singleClickPaste"),
    def_toggle!("clip-focus-search", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "autoFocusSearchOnShow", "clipboard.updateSettings", "false", "呼出时自动聚焦顶部搜索框", "Auto-Focus Search on Open", "打开面板瞬间直接打字筛选（100% 兼容中文输入法）", "Focus search input on open", "autoFocusSearchOnShow"),
    def_toggle!("clip-hide-pin-other", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Advanced, "clipboard", "hidePinnedInOtherCategories", "clipboard.updateSettings", "false", "在非「置顶」分类中隐藏已置顶条目", "Hide Pinned in Other Categories", "保持文本/图片等常规分类列表更清爽不重复", "Avoid repeating pinned entries inside other tabs", "hidePinnedInOtherCategories"),
    def_toggle!("clip-preview-pane", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "showPreviewPane", "clipboard.updateSettings", "true", "默认显示右侧详情栏", "Show Side Preview Pane", "开启时以双栏展示完整内容；关闭时自动收窄为单栏并独立记忆各自宽度", "Show side detail pane; toggling automatically resizes between independent single/split widths", "showPreviewPane")
        .with_dep("clip-minimal", DepCondition::Falsy, DepUnmetBehavior::Disable, "极简单列紧凑模式会收起右侧预览栏", "Minimal single-column mode collapses the side preview pane"),
    def_choice!("clip-hover-preview", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "hoverPreviewMode", "clipboard.updateSettings", "\"single_only\"", CLIP_HOVER_PREVIEW_CHOICES, "悬停放大预览浮窗", "Hover Quick Preview Popup", "鼠标悬停在大图、长图、长文本或多文件卡片上时在窗外展开高清无焦点预览", "Show frameless quick preview popup outside the clipboard window when hovering images, long text, or file lists", "hoverPreviewMode hover preview image"),
    def_toggle!("clip-minimal", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Advanced, "clipboard", "minimalMode", "clipboard.updateSettings", "false", "极简单列紧凑模式", "Minimal Single-Column Mode", "收起冗余装饰与预览区，适合小屏极速单手选贴", "Compact single-column list mode", "minimalMode"),
    def_choice!("clip-density", "clipboard", "behavior", "粘贴与展示行为", "Paste & Display Behavior", SettingLevel::Standard, "clipboard", "listDensity", "clipboard.updateSettings", "\"comfortable\"", CLIP_DENSITY_CHOICES, "列表排版密度", "List Density", "宽松卡片（最多 3 行预览）、标准双行（2 行预览）或紧凑单行（同屏展示最多条数）", "Comfortable cards (up to 3 preview lines), standard rows (2 lines), or compact single-line (most items per screen)", "listDensity"),

    def_choice!("clip-pos-mode", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Standard, "clipboard", "windowPositionMode", "clipboard.updateSettings", "\"follow_mouse\"", CLIP_POS_CHOICES, "窗口弹出位置策略", "Window Placement Mode", "跟随光标弹出、记住上次拖拽位置或固定绝对坐标", "Where clipboard window appears", "windowPositionMode"),
    def_int!("clip-win-w", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Advanced, "clipboard", "windowWidthDip", "clipboard.updateSettings", "760", 380, 2400, 20, "dp", "面板默认宽度", "Window Width", "按逻辑像素设定历史剪贴板弹窗宽度（380~2400）", "Clipboard window width in DIP", "windowWidthDip"),
    def_int!("clip-win-h", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Advanced, "clipboard", "windowHeightDip", "clipboard.updateSettings", "560", 360, 1600, 20, "dp", "面板默认高度", "Window Height", "按逻辑像素设定历史剪贴板弹窗高度（360~1600）", "Clipboard window height in DIP", "windowHeightDip"),
    def_int!("clip-fixed-x", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Standard, "clipboard", "fixedX", "clipboard.updateSettings", "0", -16000, 16000, 10, "px", "固定模式水平坐标 X", "Fixed X Coordinate", "选择「固定坐标」定位模式时的屏幕绝对 X 坐标", "Absolute screen X coordinate in fixed placement mode", "fixedX clipboard anchor")
        .with_dep("clip-pos-mode", DepCondition::Equals("fixed"), DepUnmetBehavior::Hide, "仅在「固定坐标」定位模式下生效", "Only active in 'Fixed' placement mode"),
    def_int!("clip-fixed-y", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Standard, "clipboard", "fixedY", "clipboard.updateSettings", "0", -16000, 16000, 10, "px", "固定模式垂直坐标 Y", "Fixed Y Coordinate", "选择「固定坐标」定位模式时的屏幕绝对 Y 坐标", "Absolute screen Y coordinate in fixed placement mode", "fixedY clipboard anchor")
        .with_dep("clip-pos-mode", DepCondition::Equals("fixed"), DepUnmetBehavior::Hide, "仅在「固定坐标」定位模式下生效", "Only active in 'Fixed' placement mode"),
    def_toggle!("clip-lock-bounds", "clipboard", "behavior", "窗口定位与尺寸", "Window Placement & Size", SettingLevel::Standard, "clipboard", "lockWindowBounds", "clipboard.updateSettings", "false", "锁定窗口位置与尺寸", "Lock Window Bounds", "防止无意拖歪或改变固定窗口大小", "Prevent accidental move/resize", "lockWindowBounds"),

    // Tab 2: privacy（数据与隐私）
    def_int!("clip-max-items", "clipboard", "privacy", "数据保留与容量策略", "Data Retention & Limits", SettingLevel::Essential, "clipboard", "maxItems", "clipboard.updateSettings", "5000", 20, 5000, 50, "", "历史记录保留最大条数", "Max History Items", "原生本地存储引擎支持 20~5000 条丝滑零卡顿", "Maximum non-pinned items retained (20-5000)", "maxItems 5000"),
    def_int!("clip-max-days", "clipboard", "privacy", "数据保留与容量策略", "Data Retention & Limits", SettingLevel::Standard, "clipboard", "maxDays", "clipboard.updateSettings", "30", 0, 3650, 5, "d", "自动过期天数（0 为永久）", "Retention Days (0=Forever)", "超期未置顶记录将自动清理（默认 30 天）", "Auto-expire items older than N days", "maxDays"),
    def_toggle!("clip-cap-img", "clipboard", "privacy", "媒体与文件捕获范围", "Media & File Capture", SettingLevel::Standard, "clipboard", "captureImages", "clipboard.updateSettings", "true", "捕获并缩略保存剪贴板图片", "Capture Images", "支持图片快速预览与一键贴图", "Save copied images into history", "captureImages"),
    def_int!("clip-max-img", "clipboard", "privacy", "媒体与文件捕获范围", "Media & File Capture", SettingLevel::Standard, "clipboard", "maxImageMb", "clipboard.updateSettings", "16", 1, 64, 1, "MB", "单张图片捕获体积上限", "Max Image Size", "超过上限的超大图将跳过落盘以保护磁盘空间", "Skip images larger than limit", "maxImageMb")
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
    // 6. 屏幕触发角 (hotcorner) — hotcorner.updateSettings
    //    说明：四个角的 { actionType, commandIndex, keyStroke } 对象编辑器
    //    由 GPUI 专属可视化舞台直接读写 hotcorner.updateSettings，此处仅保留标量配置
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("hc-enabled", "hotcorner", "", "触发角总控与避让", "Hot Corners Control", SettingLevel::Essential, "hotcorner", "enabled", "hotcorner.updateSettings", "false", "启用屏幕四角触发", "Enable Hot Corners", "光标轻推屏幕四角毫秒级呼出高频功能", "Trigger actions by pushing cursor into screen corners", "hotcorner enable chufajiao"),
    def_toggle!("hc-bypass-fs", "hotcorner", "", "触发角总控与避让", "Hot Corners Control", SettingLevel::Standard, "hotcorner", "autoBypassFullscreen", "hotcorner.updateSettings", "true", "全屏应用自动避让", "Auto-Bypass Fullscreen", "玩全屏游戏或观影时自动静默屏幕四角", "Pause corners in fullscreen apps", "hotcorner fullscreen")
        .with_dep("hc-enabled", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用屏幕四角触发", "Enable Hot Corners first"),
    def_int!("hc-delay", "hotcorner", "", "触发时机", "Trigger Timing", SettingLevel::Standard, "hotcorner", "delay", "hotcorner.updateSettings", "300", 100, 1000, 50, "ms", "角落停留触发延迟", "Corner Dwell Delay", "调大可减少滑过屏幕边缘时的意外误触（100~1000 ms，默认 300 ms）", "Hold time before corner triggers (100-1000 ms)", "hotcorner delay")
        .with_dep("hc-enabled", DepCondition::Truthy, DepUnmetBehavior::Disable, "需先启用屏幕四角触发", "Enable Hot Corners first"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 7. 快捷短语 (text_expander) — textExpander.updateSettings（总启停收归「功能模块」）
    // ═══════════════════════════════════════════════════════════════════════════
    def_toggle!("te-auto-excl", "text_expander", "", "短语引擎与隐私守卫", "Engine & Privacy Guard", SettingLevel::Essential, "text_expander", "autoExcludeSensitiveApps", "textExpander.updateSettings", "true", "自动避让密码管理器与安全终端", "Auto-Exclude Password Managers", "在 KeePass / 1Password / Bitwarden / 银行密码框内自动静默", "Automatically pause inside password managers", "autoExcludeSensitiveApps password"),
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

    // 9. 键盘映射 (keyboard_remapper) — 2 页签 (rules / filters)，全工作台直出，总启停收归「功能模块」
    // 10. 全局快速搜索 (search) — 4 页签真实 RPC (search.saveSettings)
    def_hotkey!("srch-hk-main", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Essential, "Toggle Search", "全局快速搜索呼出快捷键", "Instant Search Shortcut", "毫秒级搜索全盘文件、应用、书签与文档内容", "Open Instant Search anywhere", "search hotkey alt+space sousuo"),
    def_hotkey!("srch-hk-folder", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "Search In Current Folder", "限定当前目录极速搜索快捷键", "Search In Current Folder Shortcut", "在资源管理器中一键只搜当前文件夹内部文件", "Search strictly within active Explorer folder", "folder search hotkey"),
    def_text!("srch-preview-sc", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "previewShortcut", "search.saveSettings", "\"Alt+P\"", "搜索结果快速预览快捷键", "Quick Preview Shortcut", "在搜索窗口内快速打开/关闭 QuickLook 预览面板（默认 Alt+P）", "Shortcut inside Search to toggle QuickLook preview", "previewShortcut quicklook"),
    def_toggle!("srch-hide-blur", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Essential, "search", "hideOnBlur", "search.saveSettings", "false", "点击窗外失焦时自动隐藏", "Auto-Hide on Focus Loss", "类似 Listary / uTools，点击外部立即收起", "Hide search window when clicking outside", "search hideOnBlur"),
    def_toggle!("srch-hide-open", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Essential, "search", "hideOnOpen", "search.saveSettings", "false", "回车打开目标文件后自动隐藏", "Hide After Opening Item", "启动程序或打开文档后自动收起搜索框", "Dismiss search after launching result", "search hideOnOpen"),
    def_toggle!("srch-clear-show", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "clearQueryOnShow", "search.saveSettings", "false", "每次呼出清空上次输入关键词", "Clear Query on Open", "关闭则自动全选上次关键词方便接着查或直接覆盖", "Reset search text each time opened", "clearQueryOnShow"),
    def_toggle!("srch-bypass-fs", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "autoBypassFullscreen", "search.saveSettings", "true", "全屏应用自动避让搜索热键", "Auto-Bypass Fullscreen", "全屏游戏或观影中自动静默搜索热键防止误切桌面", "Avoid opening Search over fullscreen apps", "autoBypassFullscreen"),
    def_toggle!("srch-auto-scope", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "autoScopeActiveFolder", "search.saveSettings", "false", "在资源管理器内自动限定当前文件夹", "Auto-Scope Active Explorer Folder", "从资源管理器呼出全局搜索时自动附带当前目录范围过滤", "Scope search to active Explorer directory automatically", "autoScopeActiveFolder"),
    def_toggle!("srch-explorer-type", "search", "general", "呼出热键与窗口行为", "Hotkeys & Window Behavior", SettingLevel::Standard, "search", "explorerTypeToSearch", "search.saveSettings", "true", "在资源管理器文件区直接打字搜索当前目录", "Type Directly in Explorer to Search Folder", "在资源管理器文件列表区直接敲字母或数字，自动呼出全局搜索并锁定当前文件夹（自动避让重命名、地址栏与空格预览）", "Start typing in Windows Explorer file list to open Search scoped to the current folder", "explorerTypeToSearch direct type explorer folder"),

    def_toggle!("srch-pinyin", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Essential, "search", "pinyinEnabled", "search.saveSettings", "true", "启用中文全拼与首字母检索", "Pinyin & Initials Matching", "输入 jh 或 jihua 毫秒匹配中文文件名", "Match Chinese filenames by Pinyin", "pinyinEnabled"),
    def_toggle!("srch-live-ref", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "liveRefreshEnabled", "search.saveSettings", "true", "USN 文件变动实时刷新结果", "Live USN Result Refresh", "搜索窗口打开期间新创建或重命名的文件毫秒级自动刷新", "Refresh open search results live on filesystem changes", "liveRefreshEnabled"),
    def_choice!("srch-def-mode", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "defaultSearchMode", "search.saveSettings", "\"name\"", SEARCH_MODE_CHOICES, "呼出默认检索模式", "Default Search Mode", "仅匹配文件名、文件名+正文双搜或仅搜正文内容", "Default filename vs content search mode", "defaultSearchMode name both content"),
    def_choice!("srch-ranking", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "rankingProfile", "search.saveSettings", "\"balanced_frecency\"", SEARCH_RANKING_CHOICES, "智能排序权重档案", "Result Ranking Profile", "选择启动器优先、文件优先或书签与开发排序预设（与搜索窗 7 类排序协同生效）", "Choose Launcher First, Files First, or Bookmarks & Dev preset", "rankingProfile frecency"),
    def_toggle!("srch-path", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Advanced, "search", "matchPath", "search.saveSettings", "false", "默认同时匹配完整父目录路径", "Match Full Path", "关闭则优先精准匹配文件名，结果更干净", "Match directory path in addition to filename", "matchPath"),
    def_toggle!("srch-case", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Advanced, "search", "caseSensitive", "search.saveSettings", "false", "默认区分大小写", "Case Sensitive", "开启后严格区分英文大小写", "Case-sensitive filename matching", "caseSensitive"),
    def_choice!("srch-def-cat", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "defaultCategory", "search.saveSettings", "\"all\"", SEARCH_CAT_CHOICES, "呼出默认搜索分类", "Default Category", "打开搜索窗时默认选中的标签页", "Default tab on open", "defaultCategory")
        .with_dep("srch-def-mode", DepCondition::NotEquals("content"), DepUnmetBehavior::Hide, "仅搜正文内容模式不区分默认分类", "Content-only search mode ignores default category"),
    def_choice!("srch-icon", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Advanced, "search", "iconStyle", "search.saveSettings", "\"native\"", SEARCH_ICON_CHOICES, "结果列表图标风格", "Result Icon Style", "使用原生 Shell 缩略图标或极致轻量矢量图标", "Native Shell or vector icons", "iconStyle"),
    def_int!("srch-max", "search", "general", "检索匹配与展示", "Matching & Display", SettingLevel::Standard, "search", "maxResults", "search.saveSettings", "0", 0, 10000, 50, "", "单次展示结果上限（0 为不限）", "Max Results (0=All)", "设为 0 展示全量命中（默认不限，虚拟列表最高支持 10,000 条秒显），或设定自定义上限", "Max results displayed per query (0 = unlimited, up to 10,000)", "maxResults"),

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
    def_toggle!("dlg-type-dlg", "dialog_enhancer", "behavior", "内嵌即打即搜与系统集成", "Inline Search & System Recent", SettingLevel::Advanced, "dialog", "directTypeInDialog", "dialog.updateConfig", "true", "文件对话框空白处直接打字呼出搜索", "Direct Type-to-Search in Dialog", "无需快捷键，直接敲字母即可即搜即跳", "Start typing directly inside file dialogs", "directTypeInDialog"),
    def_toggle!("dlg-type-exp", "dialog_enhancer", "behavior", "内嵌即打即搜与系统集成", "Inline Search & System Recent", SettingLevel::Advanced, "dialog", "directTypeInExplorer", "dialog.updateConfig", "false", "资源管理器内直接打字呼出极速搜索", "Direct Type-to-Search in Explorer", "类似 Listary，在文件管理器直接敲拼音/英文定位文件", "Start typing directly inside Explorer", "directTypeInExplorer"),
    def_toggle!("dlg-sys-rec", "dialog_enhancer", "behavior", "内嵌即打即搜与系统集成", "Inline Search & System Recent", SettingLevel::Standard, "dialog", "includeSystemRecent", "dialog.updateConfig", "true", "「最近」菜单融合 Windows 系统最近位置", "Merge Windows Recent Locations", "合并系统历史打开过的文件夹记录", "Include Windows Recent folders", "includeSystemRecent"),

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

    // ═══════════════════════════════════════════════════════════════════════════
    // 14. 按键回显 (keycast) — keycast.updateSettings（总启停收归「功能模块」）
    // ═══════════════════════════════════════════════════════════════════════════
    def_hotkey!("kc-hk-toggle", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Essential, "Toggle Keycast", "快速开关按键回显快捷键", "Toggle Keycast Shortcut", "演示途中一键开启或关闭按键可视化", "Quickly toggle keycast on/off", "keycast hotkey"),
    def_choice!("kc-filter", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Essential, "keycast", "filterMode", "keycast.updateSettings", "\"smart_shortcuts\"", KEYCAST_FILTER_CHOICES, "按键过滤模式", "Keystroke Filter Mode", "智能仅显组合快捷键（打字不刷屏）或显示全部按键", "Filter which keystrokes appear", "keycast filterMode"),
    def_toggle!("kc-fn", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Standard, "keycast", "includeFunctionKeys", "keycast.updateSettings", "false", "包含功能键 (F1~F12 / Esc / Enter)", "Include Function Keys", "单独按下功能键时也展示回显", "Show standalone F1-F12/Esc/Enter keys", "includeFunctionKeys")
        .with_dep("kc-filter", DepCondition::NotEquals("all_keys"), DepUnmetBehavior::Hide, "全部按键模式已自动包含所有功能键", "All Keys mode already includes all function keys"),
    def_toggle!("kc-bypass-fs", "keycast", "", "按键回显核心设置", "Keycast Core", SettingLevel::Standard, "keycast", "autoBypassFullscreen", "keycast.updateSettings", "true", "全屏游戏自动静默（PPT 演示保留）", "Auto-Bypass Fullscreen Games", "防游戏画面遮挡干扰", "Hide in fullscreen games", "keycast fullscreen"),

    def_toggle!("kc-merge", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "mergeRecentKeys", "keycast.updateSettings", "true", "连击相同按键自动合并计数 (x2 / x3)", "Merge Repeated Keys", "连续敲击同一按键时以角标计数更清爽", "Combine repeated presses with counter", "mergeRecentKeys"),
    def_int!("kc-merge-ms", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Advanced, "keycast", "mergeTimeoutMs", "keycast.updateSettings", "1200", 300, 5000, 100, "ms", "连击合并时间窗口", "Merge Timeout Window", "在此间隔内连续按键将同行合并展示（300~5000 ms）", "Time window for merging consecutive keystrokes", "mergeTimeoutMs")
        .with_dep("kc-merge", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启连击相同按键自动合并", "Enable Repeat Key Merging first"),
    def_int!("kc-duration", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "displayDurationMs", "keycast.updateSettings", "2500", 500, 10000, 500, "ms", "按键胶囊停留时长", "Display Duration", "松开按键后停留在屏幕上的毫秒数（500~10000 ms）", "How long HUD remains visible", "displayDurationMs"),
    def_int!("kc-fontsize", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "fontSize", "keycast.updateSettings", "36", 12, 64, 2, "px", "键帽字体大小", "Font Size", "大屏投屏演示时可适当调大字号（12~64 px）", "Keycap font size (12-64 px)", "keycast fontSize"),
    def_int!("kc-opacity", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "opacity", "keycast.updateSettings", "80", 20, 100, 5, "%", "浮层整体不透明度", "HUD Opacity", "调节背景胶囊透光程度（20~100%）", "HUD opacity percent", "keycast opacity"),
    def_int!("kc-mod-opa", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "modifierKeycapOpacity", "keycast.updateSettings", "50", 0, 100, 2, "%", "修饰键帽底色不透明度", "Modifier Keycap Opacity", "调节 Ctrl/Alt/Shift 修饰键微晶底色浓度（0~100%）", "Background opacity of modifier keycaps", "modifierKeycapOpacity"),
    def_color!("kc-txt-col", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "textColor", "keycast.updateSettings", "\"#FFFFFF\"", "键帽文字颜色", "Text Color", "自定义按键文字前景色（auto 跟随主题强调色）", "Keycap label color", "keycast textColor"),
    def_color!("kc-bg-col", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "backgroundColor", "keycast.updateSettings", "\"#1c1c22\"", "浮层背景色", "Background Color", "自定义胶囊背景底色", "HUD capsule background", "keycast backgroundColor"),
    def_color!("kc-mod-col", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "modifierKeycapColor", "keycast.updateSettings", "\"auto\"", "修饰键帽高亮色 (Ctrl/Alt/Shift)", "Modifier Key Color", "设为 auto 自动跟随全局强调色，或自定义修饰键胶囊底色", "Accent color for modifier keycaps", "modifierKeycapColor"),
    def_color!("kc-mod-txt-col", "keycast", "", "时序与视觉样式", "Timing & Appearance", SettingLevel::Standard, "keycast", "modifierTextColor", "keycast.updateSettings", "\"auto\"", "修饰键文字颜色（智能高对比）", "Modifier Text Color", "设为 auto 自动依据修饰键底色亮度智能切换纯黑/纯白防看不清", "Auto high-contrast or custom text color for modifier keycaps", "modifierTextColor contrast"),

    def_choice!("kc-anim-first", "keycast", "", "入场与物理动效", "Motion & Transitions", SettingLevel::Advanced, "keycast", "firstKeyAnim", "keycast.updateSettings", "\"slide\"", KEYCAST_ANIM_CHOICES, "首行按键入场动效", "First Key Animation", "新起一行按键胶囊首次出现时的入场过渡", "Entrance animation for the first keycap in a row", "firstKeyAnim"),
    def_choice!("kc-anim-sub", "keycast", "", "入场与物理动效", "Motion & Transitions", SettingLevel::Advanced, "keycast", "subsequentKeyAnim", "keycast.updateSettings", "\"fade\"", KEYCAST_ANIM_CHOICES, "同行后续按键动效", "Subsequent Key Animation", "连续按键追加到同行末尾时的过渡动画", "Entrance animation for subsequent keycaps", "subsequentKeyAnim"),
    def_toggle!("kc-anim-cascade", "keycast", "", "入场与物理动效", "Motion & Transitions", SettingLevel::Advanced, "keycast", "rowCascadeAnim", "keycast.updateSettings", "true", "换行时旧行物理级联平滑上推", "Row Cascade Push", "新起一行时历史行平滑上移让位", "Smoothly cascade previous rows when wrapping", "rowCascadeAnim"),
    def_toggle!("kc-anim-exit", "keycast", "", "入场与物理动效", "Motion & Transitions", SettingLevel::Advanced, "keycast", "exitDriftAnim", "keycast.updateSettings", "true", "淡出时轻盈飘升消融动效", "Exit Drift Fade-Out", "按键胶囊停留结束时附带轻盈上飘淡出", "Gentle upward drift while fading out", "exitDriftAnim"),

    // ═══════════════════════════════════════════════════════════════════════════
    // 15. 聚光灯与鼠标特效 (spotlight) — 形态/动效/波纹/轨迹总开关与样式网格由顶部可视化工作台呈现，总启停收归「功能模块」
    // ═══════════════════════════════════════════════════════════════════════════
    def_hotkey!("spot-hk-trigger", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Essential, "Toggle Spotlight", "聚光灯 / 电影放大触发快捷键", "Toggle Spotlight Shortcut", "支持录制双击修饰键（默认 Double+Ctrl）或任意自定义组合键", "Shortcut to toggle spotlight or cinema zoom", "triggerHotkey Toggle Spotlight"),
    def_hotkey!("spot-hk-annotator", "spotlight", "", "屏幕实时画图与标注", "Screen Drawing & Live Annotation", SettingLevel::Essential, "Toggle Screen Annotator", "屏幕实时画图 / 标注触发快捷键", "Toggle Screen Drawing Shortcut", "一键在当前桌面开启或退出实时标注画板（默认 Ctrl+Alt+D）", "Start or toggle real-time on-screen drawing overlay (default Ctrl+Alt+D)", "Toggle Screen Annotator draw annotate whiteboard"),
    def_float!("spot-annotator-hl-opacity", "spotlight", "", "屏幕实时画图与标注", "Screen Drawing & Live Annotation", SettingLevel::Standard, "screenAnnotator", "highlighterOpacity", "screenAnnotator.updateSettings", "0.36", 15, 75, 5, "%", "荧光笔不透明度", "Highlighter Opacity", "控制屏幕标注荧光笔的半透明叠色浓度（15%~75%，默认 36%）", "Control semi-transparent tint intensity of the screen highlighter (15%-75%, default 36%)", "highlighterOpacity screen annotator draw"),
    def_color!("spot-color", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "spotlightColor", "spotlight.updateSettings", "\"auto\"", "聚光灯光环颜色", "Spotlight Ring Color", "设为 auto 自动跟随系统/应用主题强调色", "Spotlight ring accent color or auto", "spotlightColor"),
    def_int!("spot-size", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "spotlightSize", "spotlight.updateSettings", "300", 80, 600, 20, "px", "聚光灯圆环直径", "Spotlight Diameter", "控制高亮可视圆圈大小（80~600 px）", "Diameter of spotlight circle", "spotlightSize"),
    def_int!("spot-anim-ms", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "animationDurationMs", "spotlight.updateSettings", "1000", 200, 3000, 100, "ms", "聚光灯聚焦动画时长", "Animation Duration", "控制聚光灯呼出与聚焦过渡时长", "Spotlight transition duration in ms", "animationDurationMs"),
    def_choice!("spot-hold-ms", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "holdDurationMs", "spotlight.updateSettings", "0", SPOT_HOLD_CHOICES, "自动保持停留时长（0 为常亮）", "Auto-Hold Duration (0=Manual)", "设为常亮或 0.8s/1.5s/3s/5s 自动退出", "Auto dismiss delay; 0 keeps active until dismissed", "holdDurationMs"),
    def_toggle!("spot-shake", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "triggerShakeMouse", "spotlight.updateSettings", "false", "快速晃动鼠标自动定位光标", "Shake Mouse to Locate Cursor", "多屏找不到鼠标时快速摇晃一下立即聚焦高亮", "Quickly shake mouse to highlight cursor", "triggerShakeMouse"),
    def_int!("spot-shake-th", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Advanced, "spotlight", "shakeThreshold", "spotlight.updateSettings", "4", 3, 20, 1, "", "晃动定位折返次数阈值", "Shake Reversal Threshold", "数值越大越不容易在快速画图或游戏中误触发（3~20）", "Direction reversals required to trigger shake locate", "shakeThreshold")
        .with_dep("spot-shake", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启晃动鼠标定位光标", "Enable Shake Mouse to Find Cursor first"),
    def_int!("spot-shake-dist", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Advanced, "spotlight", "shakeMinDistance", "spotlight.updateSettings", "400", 100, 2000, 50, "px", "晃动定位最小累计行程", "Shake Min Distance", "触发光标定位所需的最小累计移动距离（100~2000）", "Minimum cursor travel distance to trigger shake locate", "shakeMinDistance")
        .with_dep("spot-shake", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启晃动鼠标定位光标", "Enable Shake Mouse to Find Cursor first"),
    def_toggle!("spot-bypass-fs", "spotlight", "", "聚光灯与平滑放大引擎", "Spotlight & Smooth Zoom", SettingLevel::Standard, "spotlight", "autoBypassFullscreen", "spotlight.updateSettings", "true", "全屏游戏自动静默特效", "Auto-Bypass Fullscreen Games", "防全屏游戏内误触（PPT 演示保留）", "Pause FX in fullscreen games", "spotlight fullscreen"),
    def_float!("spot-zoom-lvl", "spotlight", "", "平滑放大镜参数", "Cinema Zoom Tuning", SettingLevel::Standard, "spotlight", "zoomLevel", "spotlight.updateSettings", "2.0", 125, 400, 25, "x", "平滑放大镜默认倍率", "Zoom Magnification", "放大模式下支持滚轮无级微调（1.25x ~ 4.00x）", "Default cinema zoom magnification (1.25x - 4.00x)", "zoomLevel")
        .with_domain_dep("spotlight", "doubleCtrlMode", DepCondition::OneOf(&["cinema_zoom", "cinema_zoom_ring"]), DepUnmetBehavior::Hide, "仅在电影级平滑放大模式下生效", "Only active in Smooth Zoom mode"),
    def_toggle!("spot-zoom-follow", "spotlight", "", "平滑放大镜参数", "Cinema Zoom Tuning", SettingLevel::Standard, "spotlight", "zoomFollowCursor", "spotlight.updateSettings", "true", "放大镜画面实时跟随光标平移", "Zoom Follows Cursor", "移动鼠标平滑跟拍局部细节", "Pan magnified viewport with cursor", "zoomFollowCursor")
        .with_domain_dep("spotlight", "doubleCtrlMode", DepCondition::OneOf(&["cinema_zoom", "cinema_zoom_ring"]), DepUnmetBehavior::Hide, "仅在电影级平滑放大模式下生效", "Only active in Smooth Zoom mode"),
    def_toggle!("spot-zoom-wheel", "spotlight", "", "平滑放大镜参数", "Cinema Zoom Tuning", SettingLevel::Standard, "spotlight", "zoomWheelAdjust", "spotlight.updateSettings", "true", "放大期间支持滚轮实时调节倍率", "Scroll Wheel Adjusts Zoom", "处于电影级放大态时滚动鼠标滚轮无级缩放", "Adjust magnification live with mouse wheel", "zoomWheelAdjust")
        .with_domain_dep("spotlight", "doubleCtrlMode", DepCondition::OneOf(&["cinema_zoom", "cinema_zoom_ring"]), DepUnmetBehavior::Hide, "仅在电影级平滑放大模式下生效", "Only active in Smooth Zoom mode"),

    def_color!("spot-l-col", "spotlight", "", "点击水波纹与流光轨迹配色", "Click Ripple & Trail Colors", SettingLevel::Standard, "spotlight", "leftClickColor", "spotlight.updateSettings", "\"auto\"", "左键点击波纹颜色", "Left-Click Color", "区分左键点击动作（auto 跟随强调色）", "Left click ripple color", "leftClickColor")
        .with_domain_dep("spotlight", "clickRippleEnabled", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启鼠标点击水波纹", "Enable Click Ripple Effect first"),
    def_color!("spot-r-col", "spotlight", "", "点击水波纹与流光轨迹配色", "Click Ripple & Trail Colors", SettingLevel::Standard, "spotlight", "rightClickColor", "spotlight.updateSettings", "\"#fb7185\"", "右键点击波纹颜色", "Right-Click Color", "区分右键点击动作", "Right click ripple color", "rightClickColor")
        .with_domain_dep("spotlight", "clickRippleEnabled", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启鼠标点击水波纹", "Enable Click Ripple Effect first"),
    def_color!("spot-m-col", "spotlight", "", "点击水波纹与流光轨迹配色", "Click Ripple & Trail Colors", SettingLevel::Standard, "spotlight", "middleClickColor", "spotlight.updateSettings", "\"#fbbf24\"", "中键点击波纹颜色", "Middle-Click Color", "区分中键点击动作", "Middle click ripple color", "middleClickColor")
        .with_domain_dep("spotlight", "clickRippleEnabled", DepCondition::Truthy, DepUnmetBehavior::Hide, "需先开启鼠标点击水波纹", "Enable Click Ripple Effect first"),
    def_choice!("spot-trail-cmode", "spotlight", "", "点击水波纹与流光轨迹配色", "Click Ripple & Trail Colors", SettingLevel::Standard, "spotlight", "mouseTrailColorMode", "spotlight.updateSettings", "\"rainbow\"", SPOT_TRAIL_COLOR_MODE_CHOICES, "流光轨迹色彩模式", "Trail Color Scheme", "幻彩光谱自动渐变或统一跟随应用主题强调色", "Rainbow spectrum or brand accent tint", "mouseTrailColorMode")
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

pub fn find_page_by_id(id: &str) -> Option<&'static PageDef> {
    PAGES.iter().find(|p| p.id == id)
}

pub fn find_setting_by_id(id: &str) -> Option<&'static SettingDef> {
    SETTINGS_SCHEMA.iter().find(|d| d.id == id)
}

/// 将 FloatStepper 百分位整数（如 225）转换为精确两位小数浮点（如 2.25）
pub fn float_stepper_from_hundredths(raw: i32) -> f64 {
    (raw as f64) / 100.0
}

/// 将真实浮点值（如 2.25）转换为 FloatStepper 百分位整数（如 225）
pub fn float_stepper_to_hundredths(val: f64) -> i32 {
    (val * 100.0).round() as i32
}

/// 按 SettingDef 的控件类型与默认 JSON 值类型规范化写入值：
/// - `FloatStepper`：兼容真实浮点（如 `2.25`、`0.16`）与百分位整数（如 `225`、`16`），统一钳制并输出洁净 2 位小数 JSON 浮点；
/// - `Choice`：依据 `default_json` 类型自动输出整数（如 `watermarkMode: 0|1|2`、`studioZoomMode: 1|2`、`countdownSeconds: 0|3|5|10`、`gifLoopCount: 0|-1`、`logRetentionDays: 7`）、浮点（如 `trailOutlineWidth: 1.5`）或字符串；
/// - `IntStepper`：将字符串数字或浮点稳健归一化为整数。
pub fn normalize_setting_value(def: &SettingDef, raw: Value) -> Value {
    match def.kind {
        ControlKind::FloatStepper => {
            let min_f = float_stepper_from_hundredths(def.min_val);
            let max_f = float_stepper_from_hundredths(def.max_val);
            let parsed_f = match &raw {
                Value::Number(n) => {
                    if let Some(i) = n.as_i64() {
                        // 若传入百分位整数（落在 [min_val, max_val] 且超过真实浮点上限），自动除以 100.0
                        let as_f = i as f64;
                        if i >= def.min_val as i64 && i <= def.max_val as i64 && as_f > max_f {
                            as_f / 100.0
                        } else {
                            as_f
                        }
                    } else {
                        n.as_f64().unwrap_or(min_f)
                    }
                }
                Value::String(s) => {
                    let trimmed = s.trim();
                    if let Ok(i) = trimmed.parse::<i64>() {
                        let as_f = i as f64;
                        if i >= def.min_val as i64 && i <= def.max_val as i64 && as_f > max_f {
                            as_f / 100.0
                        } else {
                            as_f
                        }
                    } else {
                        trimmed.parse::<f64>().unwrap_or(min_f)
                    }
                }
                _ => default_value(def).as_f64().unwrap_or(min_f),
            };
            let clamped = parsed_f.clamp(min_f, max_f);
            let rounded = (clamped * 100.0).round() / 100.0;
            json!(rounded)
        }
        ControlKind::Choice => {
            let dft = default_value(def);
            if dft.is_i64() || dft.is_u64() {
                let n = raw
                    .as_i64()
                    .or_else(|| raw.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                    .or_else(|| raw.as_f64().map(|f| f.round() as i64))
                    .unwrap_or_else(|| dft.as_i64().unwrap_or(0));
                json!(n)
            } else if dft.is_f64() {
                let f = raw
                    .as_f64()
                    .or_else(|| raw.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
                    .unwrap_or_else(|| dft.as_f64().unwrap_or(0.0));
                let rounded = (f * 100.0).round() / 100.0;
                json!(rounded)
            } else {
                match raw {
                    Value::String(s) => Value::String(s),
                    Value::Number(n) => Value::String(n.to_string()),
                    other => other,
                }
            }
        }
        ControlKind::IntStepper => {
            if let Some(i) = raw
                .as_i64()
                .or_else(|| raw.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                .or_else(|| raw.as_f64().map(|f| f.round() as i64))
            {
                json!(i)
            } else {
                raw
            }
        }
        _ => raw,
    }
}

/// 按点路径（如 "settings.snapZones.triggerMode" 或 "copyToClipboard"）在域缓存 JSON 中读取值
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
    let normalized_cur = if def.kind == ControlKind::FloatStepper {
        normalize_setting_value(def, cur.clone())
    } else {
        cur.clone()
    };
    let dft = default_value(def);
    match (&normalized_cur, &dft) {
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
        _ => &normalized_cur != &dft,
    }
}

/// 构造真实后端更新 RPC 载荷：
/// - `hotkey.rebind` -> `{"name": def.hotkey_or_action, "hotkey": new_value}`；
/// - `autoStart.set` -> `{"enabled": new_value}`；
/// - `window_manager`（`settings.*` 路径）-> `{"settings": { ... }}`（严格对接 `WindowKitController::updateSettings`）；
/// - `FloatStepper` / `Choice` 自动完成定点浮点或整型/字符串类型规范化。
pub fn build_domain_update_rpc(def: &SettingDef, new_value: Value) -> Option<(String, Value)> {
    if def.rpc_method.is_empty() {
        return None;
    }
    if def.rpc_method == "hotkey.rebind" {
        let name = if !def.hotkey_or_action.is_empty() {
            def.hotkey_or_action
        } else {
            def.field_path
        };
        if name.is_empty() {
            return None;
        }
        return Some((
            "hotkey.rebind".to_string(),
            json!({ "name": name, "hotkey": new_value }),
        ));
    }
    if def.field_path.is_empty() {
        return None;
    }
    if def.rpc_method == "autoStart.set" {
        return Some(("autoStart.set".to_string(), json!({ "enabled": new_value })));
    }

    let normalized = normalize_setting_value(def, new_value);

    // WindowKitController::updateSettings 接受 {"settings": { <section>: { <field>: val } }}
    if def.domain == "window_manager" && def.field_path.starts_with("settings.") {
        let mut payload = json!({});
        write_dotted_value(&mut payload, def.field_path, normalized);
        return Some((def.rpc_method.to_string(), payload));
    }

    let mut payload = json!({});
    write_dotted_value(&mut payload, def.field_path, normalized);
    Some((def.rpc_method.to_string(), payload))
}

/// 需要与 `plugins.setEnabled` 同步生命周期的页面总开关映射（全站模块总启停已统一收敛至「功能模块」页，当前无冗余页内总开关）
pub fn plugin_id_for_master_toggle(_def_id: &str) -> Option<&'static str> {
    None
}

/// 带域上下文的真实后端更新 RPC 载荷构造器：
/// - `system.updateShellMenuConfig`：整包合并 `enabled` + `shiftOnly` 防单字段覆盖；
/// - `textExpander.updateSettings` (`excludedProcesses`)：将逗号/分号文本还原为后端真实 JSON Array；
/// - `clipboard.updateSettings` (`fixedX`/`fixedY`)：自动附带 `hasFixedAnchor: true`；
/// - `windowManager.updateSettings`：
///   * 开启任一子功能开关时同步带 `settings.enabled: true` 联动主开关；
///   * 修改 `workspaces.unrelatedAction` 时同步写入兼容字段 `minimizeUnrelated`；
/// - 其余所有设置项直接复用 `build_domain_update_rpc` 单一事实源。
pub fn build_domain_update_rpc_with_context(
    domains: &HashMap<String, Value>,
    def: &SettingDef,
    new_value: Value,
) -> Option<(String, Value)> {
    if def.rpc_method == "system.updateShellMenuConfig" {
        let cur_dom = domains.get("file_locksmith");
        let mut enabled = cur_dom
            .and_then(|d| d.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut shift_only = cur_dom
            .and_then(|d| d.get("shiftOnly"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        match def.field_path {
            "enabled" => {
                if let Some(b) = new_value.as_bool() {
                    enabled = b;
                }
            }
            "shiftOnly" => {
                if let Some(b) = new_value.as_bool() {
                    shift_only = b;
                }
            }
            _ => return build_domain_update_rpc(def, new_value),
        }
        return Some((
            "system.updateShellMenuConfig".to_string(),
            json!({
                "enabled": enabled,
                "shiftOnly": shift_only,
            }),
        ));
    }
    if def.rpc_method == "textExpander.updateSettings" && def.field_path == "excludedProcesses" {
        let arr: Vec<String> = match &new_value {
            Value::Array(items) => items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect(),
            Value::String(s) => s
                .split(|c| matches!(c, ',' | ';' | '，' | '；' | '\n'))
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(|p| p.to_string())
                .collect(),
            _ => Vec::new(),
        };
        return Some((
            "textExpander.updateSettings".to_string(),
            json!({ "excludedProcesses": arr }),
        ));
    }
    if def.rpc_method == "clipboard.updateSettings"
        && matches!(def.field_path, "fixedX" | "fixedY")
    {
        let normalized = normalize_setting_value(def, new_value);
        let mut payload = json!({ "hasFixedAnchor": true });
        write_dotted_value(&mut payload, def.field_path, normalized);
        return Some(("clipboard.updateSettings".to_string(), payload));
    }
    if def.rpc_method == "windowManager.updateSettings" {
        let normalized = normalize_setting_value(def, new_value);
        let mut payload = json!({});
        write_dotted_value(&mut payload, def.field_path, normalized.clone());
        if def.field_path.starts_with("settings.features.") && normalized.as_bool() == Some(true) {
            write_dotted_value(&mut payload, "settings.enabled", json!(true));
        }
        if def.field_path == "settings.workspaces.unrelatedAction" {
            let min_unrel = normalized.as_str().is_some_and(|s| s != "keep");
            write_dotted_value(
                &mut payload,
                "settings.workspaces.minimizeUnrelated",
                json!(min_unrel),
            );
        }
        return Some(("windowManager.updateSettings".to_string(), payload));
    }
    build_domain_update_rpc(def, new_value)
}

pub fn count_modified_settings(domains: &HashMap<String, Value>) -> usize {
    SETTINGS_SCHEMA
        .iter()
        .filter(|d| is_modified(domains, d))
        .count()
}

/// 精确统计指定页面（及其当前子页签；若 `sub_tab` 为空则覆盖整页）中偏离默认值的设置项数量。
/// 纯工具/信息页（无 Schema 项）或未作改动的页面严格返回 0，杜绝跨页数字串联误导。
pub fn count_modified_settings_for_page(
    domains: &HashMap<String, Value>,
    page_id: &str,
    sub_tab: &str,
) -> usize {
    SETTINGS_SCHEMA
        .iter()
        .filter(|d| {
            d.page_id == page_id
                && (sub_tab.is_empty() || d.tab_id.is_empty() || d.tab_id == sub_tab)
                && is_modified(domains, d)
        })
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

fn value_to_match_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn check_dep_condition(val: &Value, cond: DepCondition) -> bool {
    match cond {
        DepCondition::Truthy => val.as_bool().unwrap_or(false),
        DepCondition::Falsy => !val.as_bool().unwrap_or(false),
        DepCondition::Equals(expected) => value_to_match_str(val).eq_ignore_ascii_case(expected),
        DepCondition::NotEquals(expected) => !value_to_match_str(val).eq_ignore_ascii_case(expected),
        DepCondition::OneOf(list) => {
            let cur = value_to_match_str(val);
            list.iter().any(|item| cur.eq_ignore_ascii_case(item))
        }
    }
}

fn eval_dependency_bilingual_depth(
    domains: &HashMap<String, Value>,
    def: &SettingDef,
    depth: usize,
) -> Result<(), Option<(&'static str, &'static str)>> {
    if depth >= 8 {
        return Ok(());
    }
    let Some(dep) = def.depends_on else {
        return Ok(());
    };

    if !dep.parent_id.is_empty() {
        if let Some(parent) = find_setting_by_id(dep.parent_id) {
            match eval_dependency_bilingual_depth(domains, parent, depth + 1) {
                Err(None) => return Err(None),
                Err(Some(parent_hints)) => {
                    return match dep.on_unmet {
                        DepUnmetBehavior::Hide => Err(None),
                        DepUnmetBehavior::Disable => Err(Some(parent_hints)),
                    };
                }
                Ok(()) => {}
            }
            let parent_val = resolve_domain_value(domains, parent);
            if !check_dep_condition(&parent_val, dep.condition) {
                return match dep.on_unmet {
                    DepUnmetBehavior::Hide => Err(None),
                    DepUnmetBehavior::Disable => Err(Some((dep.hint_zh, dep.hint_en))),
                };
            }
            return Ok(());
        }
    }

    if !dep.domain.is_empty() && !dep.field_path.is_empty() {
        let cur_val = domains
            .get(dep.domain)
            .and_then(|d| read_dotted_value(d, dep.field_path))
            .cloned()
            .unwrap_or(Value::Null);
        // 域缓存尚未回包（Null）时，Truthy 视为默认 false，NotEquals 视为默认满足
        let met = match (&cur_val, dep.condition) {
            (Value::Null, DepCondition::NotEquals(_)) => true,
            _ => check_dep_condition(&cur_val, dep.condition),
        };
        if !met {
            return match dep.on_unmet {
                DepUnmetBehavior::Hide => Err(None),
                DepUnmetBehavior::Disable => Err(Some((dep.hint_zh, dep.hint_en))),
            };
        }
    }

    Ok(())
}

/// 评估某条设置项的前置依赖状态（支持沿父链最多 8 层递归传播，彻底杜绝半截孤儿控件）
pub fn evaluate_dependency(domains: &HashMap<String, Value>, def: &SettingDef) -> DependencyEval {
    match eval_dependency_bilingual_depth(domains, def, 0) {
        Ok(()) => DependencyEval::Met,
        Err(None) => DependencyEval::Hidden,
        Err(Some((hint_zh, _))) => DependencyEval::Disabled(hint_zh),
    }
}

/// 评估前置依赖并返回双语禁用提示 `(hint_zh, hint_en)`（供多语言 UI 直接送入 `i18n::t_or`）
pub fn evaluate_dependency_hints(
    domains: &HashMap<String, Value>,
    def: &SettingDef,
) -> Option<(&'static str, &'static str)> {
    match eval_dependency_bilingual_depth(domains, def, 0) {
        Err(Some(hints)) => Some(hints),
        _ => None,
    }
}

/// 检查某条设置项是否被企业管理员策略只读锁定（例如 `watermarkPolicyForced`）
pub fn is_setting_locked(domains: &HashMap<String, Value>, def: &SettingDef) -> bool {
    let Some(flag) = def.locked_by_flag else {
        return false;
    };
    domains
        .get(def.domain)
        .and_then(|d| read_dotted_value(d, flag))
        .and_then(Value::as_bool)
        .unwrap_or(false)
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

    let mut candidates: Vec<(&'static SettingDef, bool)> = Vec::new();

    for def in SETTINGS_SCHEMA {
        if !is_global_search {
            if def.page_id != filter.page_id {
                continue;
            }
            if !def.tab_id.is_empty() && !filter.sub_tab.is_empty() && def.tab_id != filter.sub_tab {
                continue;
            }
        }
        let modified = is_modified(domains, def);
        if filter.modified_only && !modified {
            continue;
        }
        // 法则 1（依赖隐藏优先）：非搜索态下条件未满足的 Hide 型子项直接隐藏且不计入「展开更多」计数
        let dep_eval = evaluate_dependency(domains, def);
        if !is_global_search && !filter.modified_only && dep_eval == DependencyEval::Hidden {
            continue;
        }
        if is_global_search {
            let label = i18n
                .t_or_bilingual(def.label_key, def.fallback_zh, def.fallback_en)
                .to_ascii_lowercase();
            let desc = i18n
                .t_or_bilingual(def.desc_key, def.desc_fallback_zh, def.desc_fallback_en)
                .to_ascii_lowercase();
            let section = i18n
                .t_or_bilingual("", def.section_zh, def.section_en)
                .to_ascii_lowercase();
            let hay = format!(
                "{} {} {} {} {} {} {} {} {} {}",
                label,
                desc,
                section,
                def.fallback_zh.to_ascii_lowercase(),
                def.fallback_en.to_ascii_lowercase(),
                def.section_zh.to_ascii_lowercase(),
                def.section_en.to_ascii_lowercase(),
                def.keywords.to_ascii_lowercase(),
                def.page_id,
                def.id
            );
            if !tokens.iter().all(|t| hay.contains(t)) {
                continue;
            }
        }

        // 法则 2（父启子随 · 同簇共进退）：当父项处于显式激活/非默认分支且已满足条件时，
        // 其 Hide 型条件子项自动随父项直出，用户刚切换父选项立即就能调对应子参数，无需翻找「展开更多」
        let promoted_by_parent = !is_global_search
            && def.level > max_direct
            && dep_eval == DependencyEval::Met
            && def.depends_on.is_some_and(|dep| {
                if dep.on_unmet != DepUnmetBehavior::Hide {
                    return false;
                }
                if !dep.parent_id.is_empty() {
                    if let Some(parent) = find_setting_by_id(dep.parent_id) {
                        return parent.level <= max_direct
                            && (is_modified(domains, parent)
                                || matches!(dep.condition, DepCondition::Equals(_) | DepCondition::OneOf(_)));
                    }
                }
                !dep.domain.is_empty()
            });

        // 法则 3（非默认高级项自动浮现）：用户主动修改过的高级设置自动直出并带「已修改」徽标，杜绝黑箱生效
        let is_primary = is_global_search
            || filter.modified_only
            || def.level <= max_direct
            || modified
            || promoted_by_parent;
        candidates.push((def, is_primary));
    }

    // 法则 4（最小折叠收益护栏）：非搜索/非仅看已改态下，若当前页/Tab 即将被折叠的项仅 1~2 项
    // 或直显主项数为 0，直接提升为按原序直显且隐藏数归 0，彻底杜绝「为藏 1~2 个开关造一张大折叠卡」
    let deferred_count = candidates.iter().filter(|(_, p)| !*p).count();
    let primary_count = candidates.len().saturating_sub(deferred_count);
    let bypass_folding = !is_global_search
        && !filter.modified_only
        && deferred_count > 0
        && (deferred_count <= 2 || primary_count == 0);

    let mut primary_items = Vec::new();
    let mut advanced_items = Vec::new();
    let mut hidden_advanced_count = 0usize;

    for (def, is_primary) in candidates {
        if is_primary || bypass_folding {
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

    /// 自动化契约守卫：确保 0 重复 ID、0 裸 config.set 猜键名、0 禁用营销字样、24 页完整覆盖
    #[test]
    fn schema_enforces_real_rpc_contracts_zero_geek_wording_and_24_pages() {
        assert_eq!(PAGES.len(), 24);
        assert!(find_page_by_id("workflows").is_some());
        let todo_page = find_page_by_id("todo").unwrap();
        assert!(!todo_page.sub_fallback_zh.contains("SQLite"));
        assert!(!todo_page.sub_fallback_en.contains("SQLite"));
        assert!(!todo_page.sub_fallback_zh.contains("WAL"));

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
            "screenAnnotator.updateSettings",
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
                "forbidden wording in {}",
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
            assert!(
                serde_json::from_str::<Value>(def.default_json).is_ok(),
                "invalid default_json in {}",
                def.id
            );
            // 校验 window_manager 所有非热键/非动作项严格带 settings. 前缀
            if def.domain == "window_manager" {
                assert!(
                    def.field_path.starts_with("settings."),
                    "window_manager setting {} must use 'settings.' prefix, got '{}'",
                    def.id,
                    def.field_path
                );
            }
            // 校验 FloatStepper 范围合法且真实区间与百分位区间不相交
            if def.kind == ControlKind::FloatStepper {
                assert!(def.min_val < def.max_val && def.step_val > 0, "invalid FloatStepper bounds in {}", def.id);
                let dft_f = default_value(def).as_f64().expect("FloatStepper default must be float");
                let min_f = float_stepper_from_hundredths(def.min_val);
                let max_f = float_stepper_from_hundredths(def.max_val);
                assert!(
                    dft_f >= min_f - 1e-6 && dft_f <= max_f + 1e-6,
                    "FloatStepper default {} out of range [{}, {}] in {}",
                    dft_f,
                    min_f,
                    max_f,
                    def.id
                );
            }
            if let Some(dep) = def.depends_on {
                assert!(
                    !dep.hint_zh.is_empty() && !dep.hint_en.is_empty(),
                    "setting {} dependency must provide both hint_zh and hint_en",
                    def.id
                );
                if !dep.parent_id.is_empty() {
                    assert!(
                        find_setting_by_id(dep.parent_id).is_some(),
                        "setting {} depends on unknown parent '{}'",
                        def.id,
                        dep.parent_id
                    );
                }
            }
        }
        assert!(SETTINGS_SCHEMA.len() >= 180, "expected full 24-page calibrated schema coverage");
    }

    #[test]
    fn dependency_engine_hides_unmet_children_promotes_active_clusters_and_reveals_modified_advanced() {
        let i18n = SettingsI18n::from_tag("zh-CN");
        let mut domains = HashMap::new();

        // 1. 默认 mp4_h264 下 GIF 选项被 Hide 隐藏，且不计入 hidden_advanced_count
        let rec_filter = QueryFilter {
            page_id: "capture",
            sub_tab: "recording",
            search_query: "",
            modified_only: false,
            view_mode: SettingsViewMode::Standard,
            page_advanced_expanded: false,
        };
        let out_mp4 = query_settings(&domains, &i18n, &rec_filter);
        assert!(!out_mp4.primary_items.iter().any(|d| d.id == "rec-gif-loop"));

        // 2. 切换为 gif 后 GIF 选项立刻自动直显，同时音频项进入 Disabled 状态
        domains.insert("recording".into(), json!({ "format": "gif" }));
        let out_gif = query_settings(&domains, &i18n, &rec_filter);
        assert!(out_gif.primary_items.iter().any(|d| d.id == "rec-gif-loop"));
        let sys_audio = find_setting_by_id("rec-sys-audio").unwrap();
        assert!(matches!(evaluate_dependency(&domains, sys_audio), DependencyEval::Disabled(_)));

        // 3. 简洁模式下，修改某个高阶项后自动浮现到 primary_items
        domains.insert("general".into(), json!({ "logLevel": "debug" }));
        let gen_simple = QueryFilter {
            page_id: "general",
            sub_tab: "",
            search_query: "",
            modified_only: false,
            view_mode: SettingsViewMode::Simple,
            page_advanced_expanded: false,
        };
        let out_gen = query_settings(&domains, &i18n, &gen_simple);
        assert!(out_gen.primary_items.iter().any(|d| d.id == "gen-log-level"));

        // 4. 企业水印策略锁定检测
        domains.insert("capture".into(), json!({ "watermarkPolicyForced": true }));
        assert!(is_setting_locked(&domains, find_setting_by_id("stu-wm-cap").unwrap()));
        assert!(is_setting_locked(&domains, find_setting_by_id("stu-wm-text").unwrap()));
    }

    #[test]
    fn forbidden_fictional_fields_are_removed() {
        assert!(find_setting_by_id("gen-beta").is_none());
        assert!(find_setting_by_id("stu-zpreset").is_none());
        assert!(find_setting_by_id("rm-bypass-fs").is_none());
        assert!(find_setting_by_id("rm-bypass-rem").is_none());
        assert!(find_setting_by_id("hc-tl").is_none());
        assert!(find_setting_by_id("hc-tr").is_none());
        assert!(find_setting_by_id("hc-bl").is_none());
        assert!(find_setting_by_id("hc-br").is_none());
        // 7 个重复模块总开关与冗余/双份输入框已统一清理
        for removed in [
            "dlg-enabled",
            "clip-enabled",
            "te-enabled",
            "rm-enabled",
            "kc-enabled",
            "spot-enabled",
            "rem-enabled",
            "clip-excl-apps",
            "srch-apps",
            "srch-bm",
        ] {
            assert!(
                find_setting_by_id(removed).is_none(),
                "removed setting '{removed}' must not exist in SETTINGS_SCHEMA"
            );
            assert_eq!(plugin_id_for_master_toggle(removed), None);
        }
    }

    #[test]
    fn structured_sub_tabs_content_formats_and_search_alignment_match_ssot() {
        // 1. 3 个重点页结构化双页签契约
        assert_eq!(default_sub_tab("dialog_enhancer"), "behavior");
        assert_eq!(default_sub_tab("clipboard"), "behavior");
        assert_eq!(default_sub_tab("keyboard_remapper"), "rules");
        let tabs_for = |pid: &str| -> Vec<&str> {
            PAGE_TABS
                .iter()
                .filter(|t| t.page_id == pid)
                .map(|t| t.id)
                .collect()
        };
        assert_eq!(tabs_for("dialog_enhancer"), vec!["behavior", "lists"]);
        assert_eq!(tabs_for("clipboard"), vec!["behavior", "privacy"]);
        assert_eq!(tabs_for("keyboard_remapper"), vec!["rules", "filters"]);
        // dialog_enhancer 全部项归入 behavior，clipboard 容量/媒体项归入 privacy
        for def in SETTINGS_SCHEMA.iter().filter(|d| d.page_id == "dialog_enhancer") {
            assert_eq!(def.tab_id, "behavior", "dialog_enhancer {} must be in behavior tab", def.id);
        }
        assert_eq!(find_setting_by_id("clip-max-items").unwrap().tab_id, "privacy");
        assert_eq!(find_setting_by_id("clip-max-days").unwrap().tab_id, "privacy");
        assert_eq!(find_setting_by_id("clip-hk-main").unwrap().tab_id, "behavior");
        assert_eq!(
            SETTINGS_SCHEMA.iter().filter(|d| d.page_id == "keyboard_remapper").count(),
            0
        );

        // 2. 搜索页分类含 "system"，排序预设与搜索窗 1:1 对齐
        let srch_cat = find_setting_by_id("srch-def-cat").unwrap();
        assert!(srch_cat.choices.iter().any(|c| c.value == "system"));
        let srch_rank = find_setting_by_id("srch-ranking").unwrap();
        let rank_pairs: Vec<(&str, &str, &str)> = srch_rank
            .choices
            .iter()
            .map(|c| (c.value, c.fallback_zh, c.fallback_en))
            .collect();
        assert_eq!(
            rank_pairs,
            vec![
                ("balanced_frecency", "启动器优先", "Launcher First"),
                ("files_first", "文件优先", "Files First"),
                ("launcher_first", "书签与开发", "Bookmarks & Dev"),
            ]
        );

        // 3. 153+ 内置全文检索格式单一事实源 0 重复且覆盖完整
        let mut seen = HashSet::new();
        for cat in SEARCH_CONTENT_FORMAT_CATEGORIES {
            assert!(!cat.label_key.is_empty());
            assert!(!cat.label_zh.is_empty());
            assert!(!cat.label_en.is_empty());
            for &ext in cat.extensions {
                assert!(seen.insert(ext), "duplicate content format extension: {ext}");
            }
        }
        assert_eq!(seen.len(), builtin_content_format_count());
        assert!(seen.len() >= 153, "expected >=153 built-in formats, got {}", seen.len());
        for must_have in ["ch", "pld", "prc", "fnc", "trg", "ofd", "wgsl", "json5", "xmind", "dwg", "cdr", "wps", "et", "dps"] {
            assert!(seen.contains(must_have), "missing expected content format .{must_have}");
        }
    }

    #[test]
    fn query_settings_minimum_folding_benefit_guard_promotes_tiny_advanced_sets() {
        let domains = HashMap::new();
        let i18n = SettingsI18n::from_tag("zh-CN");

        // search/service 在 Standard 下原本仅藏 1 项 (srch-keep-win)，护栏直接提升直显，隐藏数归 0
        let svc_std = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "search",
                sub_tab: "service",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
            },
        );
        assert_eq!(svc_std.hidden_advanced_count, 0);
        assert!(svc_std.advanced_items.is_empty());
        assert!(svc_std.primary_items.iter().any(|d| d.id == "srch-keep-win"));

        // search/integration 在 Standard 下仅藏 1 项 (srch-ev-compat)，护栏提升直显
        let int_std = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "search",
                sub_tab: "integration",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
            },
        );
        assert_eq!(int_std.hidden_advanced_count, 0);
        assert!(int_std.primary_items.iter().any(|d| d.id == "srch-ev-compat"));

        // dialog_enhancer/behavior 在 Standard 下仅藏 2 项 (dlg-type-dlg, dlg-type-exp)，护栏提升直显
        let dlg_std = query_settings(
            &domains,
            &i18n,
            &QueryFilter {
                page_id: "dialog_enhancer",
                sub_tab: "behavior",
                search_query: "",
                modified_only: false,
                view_mode: SettingsViewMode::Standard,
                page_advanced_expanded: false,
            },
        );
        assert_eq!(dlg_std.hidden_advanced_count, 0);
        assert!(dlg_std.primary_items.iter().any(|d| d.id == "dlg-type-dlg"));
        assert!(dlg_std.primary_items.iter().any(|d| d.id == "dlg-type-exp"));

        // general 在 Standard 下待藏 5 项 (>= 3)，仍保持渐进折叠
        let gen_std = query_settings(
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
        assert!(gen_std.hidden_advanced_count >= 3);
    }

    #[test]
    fn float_stepper_serializes_and_tracks_modified_accurately() {
        let zoom_def = find_setting_by_id("spot-zoom-lvl").unwrap();
        assert_eq!(zoom_def.kind, ControlKind::FloatStepper);

        // 百分位整数 250 -> 2.5 浮点
        let (m1, p1) = build_domain_update_rpc(zoom_def, json!(250)).unwrap();
        assert_eq!(m1, "spotlight.updateSettings");
        assert!((p1["zoomLevel"].as_f64().unwrap() - 2.5).abs() < 1e-6);

        // 真实浮点 1.75 -> 1.75 浮点
        let (_, p2) = build_domain_update_rpc(zoom_def, json!(1.75)).unwrap();
        assert!((p2["zoomLevel"].as_f64().unwrap() - 1.75).abs() < 1e-6);

        // 水印透明度：百分位 28 -> 0.28，真实浮点 0.16 -> 0.16
        let wm_opa = find_setting_by_id("stu-wm-opa").unwrap();
        assert_eq!(wm_opa.kind, ControlKind::FloatStepper);
        let (_, p_opa) = build_domain_update_rpc(wm_opa, json!(28)).unwrap();
        assert!((p_opa["watermarkOpacity"].as_f64().unwrap() - 0.28).abs() < 1e-6);

        let mut domains = HashMap::new();
        domains.insert("spotlight".to_string(), json!({ "zoomLevel": 2.0 }));
        assert!(!is_modified(&domains, zoom_def));
        domains.insert("spotlight".to_string(), json!({ "zoomLevel": 2.25 }));
        assert!(is_modified(&domains, zoom_def));

        let trail_w = find_setting_by_id("gst-trail-w").unwrap();
        assert_eq!(trail_w.kind, ControlKind::FloatStepper);
        let (_, p_tw) = build_domain_update_rpc(trail_w, json!(350)).unwrap();
        assert!((p_tw["trailWidth"].as_f64().unwrap() - 3.5).abs() < 1e-6);
    }

    #[test]
    fn choice_auto_serializes_integers_floats_and_strings_by_default_type() {
        let wm_mode = find_setting_by_id("stu-wm-mode").unwrap();
        let (m, p) = build_domain_update_rpc(wm_mode, json!("1")).unwrap();
        assert_eq!(m, "capture.updateSettings");
        assert_eq!(p, json!({ "watermarkMode": 1 }));

        let stu_zmode = find_setting_by_id("stu-zmode").unwrap();
        let (_, p) = build_domain_update_rpc(stu_zmode, json!("2")).unwrap();
        assert_eq!(p, json!({ "studioZoomMode": 2 }));

        let rec_cd = find_setting_by_id("rec-countdown").unwrap();
        let (_, p) = build_domain_update_rpc(rec_cd, json!("5")).unwrap();
        assert_eq!(p, json!({ "countdownSeconds": 5 }));

        let gif_loop = find_setting_by_id("rec-gif-loop").unwrap();
        let (_, p) = build_domain_update_rpc(gif_loop, json!("-1")).unwrap();
        assert_eq!(p, json!({ "gifLoopCount": -1 }));

        let log_days = find_setting_by_id("gen-log-days").unwrap();
        let (_, p) = build_domain_update_rpc(log_days, json!("30")).unwrap();
        assert_eq!(p, json!({ "logRetentionDays": 30 }));

        let outline = find_setting_by_id("gst-trail-outline").unwrap();
        let (_, p) = build_domain_update_rpc(outline, json!("2.5")).unwrap();
        assert!((p["trailOutlineWidth"].as_f64().unwrap() - 2.5).abs() < 1e-6);

        let picasa_zoom = find_setting_by_id("pic-zoom").unwrap();
        let (_, p) = build_domain_update_rpc(picasa_zoom, json!("200")).unwrap();
        assert_eq!(p, json!({ "defaultZoomMode": "200" }));
    }

    #[test]
    fn rpc_builders_handle_hotkeys_autostart_window_manager_and_shell_menu_context() {
        // 1. hotkey.rebind
        let tr_sel = find_setting_by_id("tr-hk-quick").unwrap();
        assert_eq!(tr_sel.hotkey_or_action, "Translate Selection");
        let (m, p) = build_domain_update_rpc(tr_sel, json!("Alt+X")).unwrap();
        assert_eq!(m, "hotkey.rebind");
        assert_eq!(p, json!({ "name": "Translate Selection", "hotkey": "Alt+X" }));

        let ws_hk = find_setting_by_id("wm-hk-ws-hub").unwrap();
        assert_eq!(ws_hk.hotkey_or_action, "WindowKit: Open Workspace Hub");
        let (m, p) = build_domain_update_rpc(ws_hk, json!("Alt+W")).unwrap();
        assert_eq!(m, "hotkey.rebind");
        assert_eq!(p, json!({ "name": "WindowKit: Open Workspace Hub", "hotkey": "Alt+W" }));

        // 2. autoStart.set
        let auto_start = find_setting_by_id("gen-autostart").unwrap();
        let (m, p) = build_domain_update_rpc(auto_start, json!(true)).unwrap();
        assert_eq!(m, "autoStart.set");
        assert_eq!(p, json!({ "enabled": true }));

        // 3. windowManager.updateSettings 嵌套 {"settings": {...}}
        let snap_en = find_setting_by_id("wm-snap-en").unwrap();
        let (m, p) = build_domain_update_rpc(snap_en, json!(true)).unwrap();
        assert_eq!(m, "windowManager.updateSettings");
        assert_eq!(p, json!({ "settings": { "features": { "snapZones": true } } }));

        let ws_unrel = find_setting_by_id("wm-ws-unrel").unwrap();
        let (m, p) = build_domain_update_rpc(ws_unrel, json!("minimize")).unwrap();
        assert_eq!(m, "windowManager.updateSettings");
        assert_eq!(p, json!({ "settings": { "workspaces": { "unrelatedAction": "minimize" } } }));

        // 4. system.updateShellMenuConfig 上下文整包合并防覆写
        let mut domains = HashMap::new();
        domains.insert("file_locksmith".to_string(), json!({ "enabled": true, "shiftOnly": true }));
        let fl_shift = find_setting_by_id("fl-shift").unwrap();
        let (m, p) = build_domain_update_rpc_with_context(&domains, fl_shift, json!(false)).unwrap();
        assert_eq!(m, "system.updateShellMenuConfig");
        assert_eq!(p, json!({ "enabled": true, "shiftOnly": false }));

        domains.insert("file_locksmith".to_string(), json!({ "enabled": false, "shiftOnly": false }));
        let fl_en = find_setting_by_id("fl-ctx-en").unwrap();
        let (m, p) = build_domain_update_rpc_with_context(&domains, fl_en, json!(true)).unwrap();
        assert_eq!(m, "system.updateShellMenuConfig");
        assert_eq!(p, json!({ "enabled": true, "shiftOnly": false }));
    }

    #[test]
    fn calibrated_domain_contracts_match_cpp_backend() {
        // Translate 语言代码对齐 zh-Hans / zh-Hant
        let tr_target = find_setting_by_id("tr-target").unwrap();
        assert_eq!(default_value(tr_target), json!("zh-Hans"));
        assert!(tr_target.choices.iter().any(|c| c.value == "zh-Hans"));
        assert!(tr_target.choices.iter().any(|c| c.value == "zh-Hant"));
        assert!(!tr_target.choices.iter().any(|c| c.value == "zh-CN"));

        // Clipboard 热键名与上限范围
        assert_eq!(find_setting_by_id("clip-hk-qrec").unwrap().hotkey_or_action, "Toggle Paste Queue Recording");
        assert_eq!(find_setting_by_id("clip-hk-qfill").unwrap().hotkey_or_action, "Paste Queue Auto-Fill Tab");
        let clip_max = find_setting_by_id("clip-max-items").unwrap();
        assert_eq!((clip_max.min_val, clip_max.max_val), (20, 5000));

        // Search memoryMode / folder hotkey / maxResults
        let srch_mem = find_setting_by_id("srch-mem-mode").unwrap();
        assert_eq!(default_value(srch_mem), json!("idle_trim"));
        let mem_vals: Vec<&str> = srch_mem.choices.iter().map(|c| c.value).collect();
        assert_eq!(mem_vals, vec!["full_resident", "idle_trim", "idle_stop"]);
        assert_eq!(find_setting_by_id("srch-hk-folder").unwrap().hotkey_or_action, "Search In Current Folder");
        assert_eq!(default_value(find_setting_by_id("srch-max").unwrap()), json!(0));

        // Dialog ribbonPosition 4 方位
        let dlg_pos = find_setting_by_id("dlg-rib-pos").unwrap();
        assert_eq!(default_value(dlg_pos), json!("top-right"));
        let pos_vals: Vec<&str> = dlg_pos.choices.iter().map(|c| c.value).collect();
        assert_eq!(pos_vals, vec!["top-right", "top-center", "bottom-right", "bottom-center"]);

        // Picasa 8 档缩放 + 2 档窗口模式 + domain="picasa"
        let pic_zoom = find_setting_by_id("pic-zoom").unwrap();
        assert_eq!(pic_zoom.domain, "picasa");
        assert_eq!(default_value(pic_zoom), json!("auto_dpi"));
        assert_eq!(pic_zoom.choices.len(), 8);
        let pic_win = find_setting_by_id("pic-win").unwrap();
        assert_eq!(pic_win.domain, "picasa");
        assert_eq!(default_value(pic_win), json!("overlay"));

        // Keycast 范围与默认值
        let kc_font = find_setting_by_id("kc-fontsize").unwrap();
        assert_eq!((kc_font.min_val, kc_font.max_val), (12, 64));
        assert_eq!(default_value(kc_font), json!(36));
        assert_eq!(default_value(find_setting_by_id("kc-duration").unwrap()), json!(2500));
        assert_eq!(default_value(find_setting_by_id("kc-opacity").unwrap()), json!(80));
        assert_eq!(default_value(find_setting_by_id("kc-fn").unwrap()), json!(false));

        // Spotlight 已去重（模式/波纹/轨迹由可视化工作台呈现），保留热键与域级联动校验
        assert!(find_setting_by_id("spot-mode").is_none());
        assert!(find_setting_by_id("spot-ripple-style").is_none());
        assert!(find_setting_by_id("spot-trail-style").is_none());
        assert_eq!(find_setting_by_id("spot-hk-trigger").unwrap().hotkey_or_action, "Toggle Spotlight");
        assert!(find_setting_by_id("rm-caps-en").is_none());
        assert!(find_setting_by_id("tr-free-primary").is_none());
        assert!(find_setting_by_id("rec-act-start").is_none());
        assert_eq!(find_setting_by_id("srch-mem-mode").unwrap().tab_id, "service");
        let todo_open = find_setting_by_id("todo-hk-open").unwrap();
        assert_eq!(todo_open.hotkey_or_action, "Open To Do");
        assert!(todo_open.desc_fallback_zh.contains("Alt+Shift+D"));
        assert!(!todo_open.desc_fallback_zh.contains("Alt+T"));
        assert_eq!(
            find_setting_by_id("cap-hk-quick-fullscreen").unwrap().hotkey_or_action,
            "Quick Fullscreen Capture"
        );
        assert_eq!(
            find_setting_by_id("cap-hk-quick-window").unwrap().hotkey_or_action,
            "Quick Window Capture"
        );

        // General 语言 17 项 (auto + 16 语种) & 托盘 8 功能
        assert_eq!(find_setting_by_id("gen-language").unwrap().choices.len(), 17);
        assert_eq!(find_setting_by_id("gen-tray-feature").unwrap().choices.len(), 8);

        // #247 贴图阴影开关 + #230 重启保留截图历史 + #246 剪贴板去重与粘贴置顶 + OCR Shift 静默复制提示
        let pin_shadow = find_setting_by_id("cap-pin-shadow").expect("cap-pin-shadow must exist");
        assert_eq!(pin_shadow.domain, "capture");
        assert_eq!(pin_shadow.field_path, "pinShowShadow");
        assert_eq!(pin_shadow.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(pin_shadow), json!(true));
        let (m, p) = build_domain_update_rpc(pin_shadow, json!(false)).unwrap();
        assert_eq!((m.as_str(), p), ("capture.updateSettings", json!({ "pinShowShadow": false })));

        let persist_hist = find_setting_by_id("cap-persist-history").expect("cap-persist-history must exist");
        assert_eq!(persist_hist.domain, "capture");
        assert_eq!(persist_hist.field_path, "persistHistory");
        assert_eq!(persist_hist.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(persist_hist), json!(true));

        let restore_pins = find_setting_by_id("cap-restore-pins").expect("cap-restore-pins must exist");
        assert_eq!((restore_pins.domain, restore_pins.field_path, restore_pins.rpc_method), ("capture", "restorePinsOnStartup", "capture.updateSettings"));
        assert_eq!(default_value(restore_pins), json!(true));
        let (m, p) = build_domain_update_rpc(restore_pins, json!(false)).unwrap();
        assert_eq!((m.as_str(), p), ("capture.updateSettings", json!({ "restorePinsOnStartup": false })));
        let en_i18n = SettingsI18n::from_tag("en");
        assert_eq!(en_i18n.translate_zh(restore_pins.fallback_zh), restore_pins.fallback_en);
        assert_eq!(en_i18n.translate_zh(restore_pins.desc_fallback_zh), restore_pins.desc_fallback_en);

        let clip_dedup = find_setting_by_id("clip-dedup").expect("clip-dedup must exist");
        assert_eq!(clip_dedup.domain, "clipboard");
        assert_eq!(clip_dedup.field_path, "dedupEnabled");
        assert_eq!(clip_dedup.rpc_method, "clipboard.updateSettings");
        assert_eq!(default_value(clip_dedup), json!(true));

        let clip_promote = find_setting_by_id("clip-promote-paste").expect("clip-promote-paste must exist");
        assert_eq!(clip_promote.domain, "clipboard");
        assert_eq!(clip_promote.field_path, "promoteOnPaste");
        assert_eq!(clip_promote.rpc_method, "clipboard.updateSettings");
        assert_eq!(default_value(clip_promote), json!(false));

        // #259 OCR 默认换行处理 + PR #238 Alt 边缘吸附 + #217 屏幕实时画图热键/荧光笔不透明度
        let ocr_lb = find_setting_by_id("ocr-line-break-mode").expect("ocr-line-break-mode must exist");
        assert_eq!(ocr_lb.domain, "ocr");
        assert_eq!(ocr_lb.field_path, "lineBreakMode");
        assert_eq!(default_value(ocr_lb), json!("preserve"));
        assert_eq!(ocr_lb.choices.len(), 3);

        let wm_edges = find_setting_by_id("wm-altdrag-edges").expect("wm-altdrag-edges must exist");
        assert_eq!(wm_edges.field_path, "settings.altDrag.snapToEdges");
        assert_eq!(default_value(wm_edges), json!(true));

        assert_eq!(
            find_setting_by_id("spot-hk-annotator").unwrap().hotkey_or_action,
            "Toggle Screen Annotator"
        );
        let hl_opa = find_setting_by_id("spot-annotator-hl-opacity").expect("spot-annotator-hl-opacity must exist");
        assert_eq!(hl_opa.domain, "screenAnnotator");
        assert_eq!(hl_opa.field_path, "highlighterOpacity");
        assert_eq!(default_value(hl_opa), json!(0.36));

        let ocr_pres = find_setting_by_id("ocr-pres").expect("ocr-pres must exist");
        assert!(ocr_pres.desc_fallback_zh.contains("Shift"));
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
        let todo_page = find_page_by_id("todo").unwrap();
        assert_eq!(todo_page.category, PageCategory::CoreTools);
        assert_eq!(todo_page.requires_plugin, Some("todo"));

        assert!(is_page_visible_in_sidebar(find_page_by_id("general").unwrap(), &active));
        assert!(is_page_visible_in_sidebar(find_page_by_id("workflows").unwrap(), &active));
        assert!(is_page_visible_in_sidebar(find_page_by_id("capture").unwrap(), &active));
        assert!(!is_page_visible_in_sidebar(todo_page, &active));
        assert!(!is_page_visible_in_sidebar(find_page_by_id("gesture").unwrap(), &active));
        assert!(!is_page_visible_in_sidebar(find_page_by_id("spotlight").unwrap(), &active));

        active.insert("todo".to_string());
        assert!(is_page_visible_in_sidebar(todo_page, &active));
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

    #[test]
    fn region_history_cycle_key_choices_match_cpp_capture_whitelist() {
        let def = find_setting_by_id("cap-reg-key").expect("cap-reg-key must exist");
        let vals: Vec<&str> = def.choices.iter().map(|c| c.value).collect();
        assert_eq!(vals, vec!["R", "`", "F2", "F4", ""]);
    }

    #[test]
    fn gesture_campaign2_schema_contracts_and_segmented_choice_limits() {
        let hud_pos = find_setting_by_id("gst-hud-pos").expect("gst-hud-pos must exist");
        assert_eq!(hud_pos.page_id, "gesture");
        assert_eq!(hud_pos.tab_id, "appearance");
        assert_eq!(hud_pos.domain, "gesture");
        assert_eq!(hud_pos.field_path, "hudPosition");
        assert_eq!(hud_pos.rpc_method, "gesture.updateSettings");
        assert_eq!(default_value(hud_pos), json!("bottom"));
        let hud_vals: Vec<&str> = hud_pos.choices.iter().map(|c| c.value).collect();
        assert_eq!(hud_vals, vec!["bottom", "center", "cursor"]);
        let (m, p) = build_domain_update_rpc(hud_pos, json!("cursor")).unwrap();
        assert_eq!((m.as_str(), p), ("gesture.updateSettings", json!({ "hudPosition": "cursor" })));
        // 核验短标签在中文与英文均满足居右 Segmented Control 阈值（<=4 项，单项 <=20，总宽 <=54）
        for is_zh in [true, false] {
            let mut max_u = 0usize;
            let mut sum_u = 0usize;
            for opt in hud_pos.choices {
                let s = if is_zh { opt.fallback_zh } else { opt.fallback_en };
                let u: usize = s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
                max_u = max_u.max(u);
                sum_u += u;
            }
            assert!(max_u <= 20 && sum_u <= 54, "gst-hud-pos labels must stay inline segmented");
        }

        let rocker = find_setting_by_id("gst-rocker").expect("gst-rocker must exist");
        assert_eq!(rocker.page_id, "gesture");
        assert_eq!(rocker.tab_id, "algorithm");
        assert_eq!(rocker.field_path, "enableRockerGestures");
        assert_eq!(default_value(rocker), json!(true));
        let (m, p) = build_domain_update_rpc(rocker, json!(true)).unwrap();
        assert_eq!((m.as_str(), p), ("gesture.updateSettings", json!({ "enableRockerGestures": true })));

        let bypass_mod = find_setting_by_id("gst-bypass-mod").expect("gst-bypass-mod must exist");
        assert_eq!(bypass_mod.page_id, "gesture");
        assert_eq!(bypass_mod.tab_id, "algorithm");
        assert_eq!(bypass_mod.field_path, "bypassModifier");
        assert_eq!(default_value(bypass_mod), json!("none"));
        let mod_vals: Vec<&str> = bypass_mod.choices.iter().map(|c| c.value).collect();
        assert_eq!(mod_vals, vec!["none", "alt", "shift", "ctrl"]);
        let (m, p) = build_domain_update_rpc(bypass_mod, json!("alt")).unwrap();
        assert_eq!((m.as_str(), p), ("gesture.updateSettings", json!({ "bypassModifier": "alt" })));
    }

    #[test]
    fn capture_campaign3_schema_contracts_match_cpp_backend() {
        let delay = find_setting_by_id("cap-delay-secs").expect("cap-delay-secs must exist");
        assert_eq!(delay.page_id, "capture");
        assert_eq!(delay.tab_id, "screenshot");
        assert_eq!(delay.level, SettingLevel::Standard);
        assert_eq!(delay.kind, ControlKind::IntStepper);
        assert_eq!(delay.domain, "capture");
        assert_eq!(delay.field_path, "captureDelaySeconds");
        assert_eq!(delay.rpc_method, "capture.updateSettings");
        assert_eq!((delay.min_val, delay.max_val, delay.step_val), (1, 10, 1));
        assert_eq!(default_value(delay), json!(3));
        let (m, p) = build_domain_update_rpc(delay, json!(5)).unwrap();
        assert_eq!((m.as_str(), p), ("capture.updateSettings", json!({ "captureDelaySeconds": 5 })));

        let tmpl = find_setting_by_id("cap-filename-tmpl").expect("cap-filename-tmpl must exist");
        assert_eq!(tmpl.page_id, "capture");
        assert_eq!(tmpl.tab_id, "screenshot");
        assert_eq!(tmpl.level, SettingLevel::Standard);
        assert_eq!(tmpl.kind, ControlKind::TextInput);
        assert_eq!(tmpl.domain, "capture");
        assert_eq!(tmpl.field_path, "filenameTemplate");
        assert_eq!(tmpl.rpc_method, "capture.updateSettings");
        assert_eq!(default_value(tmpl), json!("Tools3000_{datetime}"));
        let (m, p) = build_domain_update_rpc(tmpl, json!("Shot_{date}_{app}_{seq}")).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("capture.updateSettings", json!({ "filenameTemplate": "Shot_{date}_{app}_{seq}" }))
        );

        let hk_delayed = find_setting_by_id("cap-hk-delayed").expect("cap-hk-delayed must exist");
        assert_eq!(hk_delayed.page_id, "capture");
        assert_eq!(hk_delayed.tab_id, "screenshot");
        assert_eq!(hk_delayed.kind, ControlKind::HotkeyRow);
        assert_eq!(hk_delayed.hotkey_or_action, "Delayed Capture");
        let (m, p) = build_domain_update_rpc(hk_delayed, json!("Ctrl+Shift+F1")).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("hotkey.rebind", json!({ "name": "Delayed Capture", "hotkey": "Ctrl+Shift+F1" }))
        );

        let hk_undo = find_setting_by_id("cap-hk-pin-undo").expect("cap-hk-pin-undo must exist");
        assert_eq!(hk_undo.page_id, "capture");
        assert_eq!(hk_undo.tab_id, "pin_region");
        assert_eq!(hk_undo.kind, ControlKind::HotkeyRow);
        assert_eq!(hk_undo.hotkey_or_action, "Pin Undo Close");
        let (m, p) = build_domain_update_rpc(hk_undo, json!("Shift+F3")).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("hotkey.rebind", json!({ "name": "Pin Undo Close", "hotkey": "Shift+F3" }))
        );
    }

    #[test]
    fn translate_and_vlm_campaign4_schema_contracts_match_unified_spec() {
        let provider = find_setting_by_id("tr-provider").expect("tr-provider must exist");
        let pvals: Vec<&str> = provider.choices.iter().map(|c| c.value).collect();
        assert_eq!(pvals, vec!["auto_free", "openai_compatible", "deepl", "claude"]);
        assert_eq!(provider.domain, "translate");
        assert_eq!(provider.rpc_method, "translate.updateSettings");

        let claude_url = find_setting_by_id("tr-claude-url").expect("tr-claude-url must exist");
        assert_eq!(claude_url.field_path, "claudeBaseUrl");
        assert_eq!(default_value(claude_url), json!("https://api.anthropic.com/v1"));

        let claude_model = find_setting_by_id("tr-claude-model").expect("tr-claude-model must exist");
        assert_eq!(claude_model.field_path, "claudeModel");
        assert_eq!(default_value(claude_model), json!("claude-3-5-haiku-latest"));

        let claude_key = find_setting_by_id("tr-claude-key").expect("tr-claude-key must exist");
        assert_eq!(claude_key.field_path, "claudeApiKey");

        let preset = find_setting_by_id("tr-prompt-preset").expect("tr-prompt-preset must exist");
        let presets: Vec<&str> = preset.choices.iter().map(|c| c.value).collect();
        assert_eq!(presets, vec!["accurate", "academic", "natural", "code", "polish", "custom"]);
        assert_eq!(default_value(preset), json!("accurate"));

        let custom_prompt = find_setting_by_id("tr-custom-prompt").expect("tr-custom-prompt must exist");
        assert_eq!(custom_prompt.field_path, "customSystemPrompt");

        let glossary = find_setting_by_id("tr-glossary").expect("tr-glossary must exist");
        assert_eq!(glossary.field_path, "glossaryText");

        let sel_icon = find_setting_by_id("tr-sel-icon").expect("tr-sel-icon must exist");
        assert_eq!(sel_icon.field_path, "selectionIconEnabled");
        assert_eq!(default_value(sel_icon), json!(false));

        let sel_bl = find_setting_by_id("tr-sel-blacklist").expect("tr-sel-blacklist must exist");
        assert_eq!(sel_bl.field_path, "selectionIconBlacklist");

        let triple_sp = find_setting_by_id("tr-triple-space").expect("tr-triple-space must exist");
        assert_eq!(triple_sp.field_path, "tripleSpaceTranslateEnabled");
        assert_eq!(default_value(triple_sp), json!(false));

        let vlm_en = find_setting_by_id("ocr-vlm-enable").expect("ocr-vlm-enable must exist");
        assert_eq!(vlm_en.page_id, "ocr");
        assert_eq!(vlm_en.tab_id, "recognize");
        assert_eq!(vlm_en.domain, "translate");
        assert_eq!(vlm_en.field_path, "vlmOcrEnabled");
        assert_eq!(vlm_en.rpc_method, "translate.updateSettings");
        assert_eq!(default_value(vlm_en), json!(false));

        let vlm_model = find_setting_by_id("ocr-vlm-model").expect("ocr-vlm-model must exist");
        assert_eq!(vlm_model.domain, "translate");
        assert_eq!(vlm_model.field_path, "vlmOcrModel");
        assert_eq!(vlm_model.rpc_method, "translate.updateSettings");

        let hk_open = find_setting_by_id("tr-hk-open-win").expect("tr-hk-open-win must exist");
        assert_eq!(hk_open.kind, ControlKind::HotkeyRow);
        assert_eq!(hk_open.hotkey_or_action, "Open Translator");
        let (m, p) = build_domain_update_rpc(hk_open, json!("Alt+Shift+T")).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("hotkey.rebind", json!({ "name": "Open Translator", "hotkey": "Alt+Shift+T" }))
        );

        // 验证依赖显隐：默认情况下 claude / custom prompt / blacklist / vlm model 自动隐藏
        let mut domains = HashMap::new();
        assert_eq!(evaluate_dependency(&domains, claude_url), DependencyEval::Hidden);
        assert_eq!(evaluate_dependency(&domains, custom_prompt), DependencyEval::Hidden);
        assert_eq!(evaluate_dependency(&domains, sel_bl), DependencyEval::Hidden);
        assert_eq!(evaluate_dependency(&domains, vlm_model), DependencyEval::Hidden);

        domains.insert(
            "translate".to_string(),
            json!({
                "provider": "claude",
                "promptPreset": "custom",
                "selectionIconEnabled": true,
                "vlmOcrEnabled": true
            }),
        );
        assert_eq!(evaluate_dependency(&domains, claude_url), DependencyEval::Met);
        assert_eq!(evaluate_dependency(&domains, custom_prompt), DependencyEval::Met);
        assert_eq!(evaluate_dependency(&domains, sel_bl), DependencyEval::Met);
        assert_eq!(evaluate_dependency(&domains, vlm_model), DependencyEval::Met);
    }

    #[test]
    fn count_modified_settings_for_page_isolates_page_and_sub_tab_accurately() {
        let mut domains = HashMap::new();
        // 仅修改通用设置中的日志级别，绝不能污染 todo / about / performance 等其他页面
        domains.insert("general".to_string(), json!({ "logLevel": "debug" }));
        assert!(count_modified_settings(&domains) >= 1);
        assert_eq!(count_modified_settings_for_page(&domains, "general", ""), 1);
        assert_eq!(count_modified_settings_for_page(&domains, "todo", ""), 0);
        assert_eq!(count_modified_settings_for_page(&domains, "about", ""), 0);
        assert_eq!(count_modified_settings_for_page(&domains, "performance", ""), 0);

        // 验证多子页签页面（ocr: recognize vs translate）按子页签严格隔离计数
        domains.insert("translate".to_string(), json!({ "provider": "claude" }));
        assert_eq!(count_modified_settings_for_page(&domains, "ocr", "recognize"), 0);
        assert!(count_modified_settings_for_page(&domains, "ocr", "translate") >= 1);
    }

    #[test]
    fn snap_zones_scroll_wheel_switch_layout_schema_contract_and_i18n() {
        let def = find_setting_by_id("wm-sz-wheel-layout")
            .expect("wm-sz-wheel-layout must exist in schema");
        assert_eq!(def.page_id, "window_manager");
        assert_eq!(def.tab_id, "snap_zones");
        assert_eq!(def.level, SettingLevel::Standard);
        assert_eq!(def.kind, ControlKind::Toggle);
        assert_eq!(def.domain, "window_manager");
        assert_eq!(def.field_path, "settings.snapZones.scrollWheelSwitchLayout");
        assert_eq!(def.rpc_method, "windowManager.updateSettings");
        assert_eq!(default_value(def), json!(true));

        let (method, payload) = build_domain_update_rpc(def, json!(false)).unwrap();
        assert_eq!(method, "windowManager.updateSettings");
        assert_eq!(
            payload,
            json!({ "settings": { "snapZones": { "scrollWheelSwitchLayout": false } } })
        );

        // 验证 16 语种词典精确反查（确保非中文语种绝不静默回退中文）
        let en = SettingsI18n::from_tag("en");
        assert_eq!(
            en.translate_zh(def.fallback_zh),
            "Scroll Wheel to Switch Layout While Dragging"
        );
        assert_eq!(
            en.translate_zh(def.desc_fallback_zh),
            "Scroll the mouse wheel while the snap overlay is active to cycle layouts on the current monitor"
        );
        let ja = SettingsI18n::from_tag("ja");
        assert_ne!(ja.translate_zh(def.fallback_zh), def.fallback_zh);
        let ar = SettingsI18n::from_tag("ar");
        assert_ne!(ar.translate_zh(def.fallback_zh), def.fallback_zh);
    }

    #[test]
    fn search_stop_service_on_exit_and_idle_stop_min_schema_contract() {
        let stop_on_exit = find_setting_by_id("srch-stop-on-exit")
            .expect("srch-stop-on-exit must exist in schema");
        assert_eq!(stop_on_exit.page_id, "search");
        assert_eq!(stop_on_exit.tab_id, "service");
        assert_eq!(stop_on_exit.level, SettingLevel::Standard);
        assert_eq!(stop_on_exit.kind, ControlKind::Toggle);
        assert_eq!(stop_on_exit.domain, "search");
        assert_eq!(stop_on_exit.field_path, "stopServiceOnExit");
        assert_eq!(stop_on_exit.rpc_method, "search.saveSettings");
        assert_eq!(default_value(stop_on_exit), json!(false));

        let (method, payload) = build_domain_update_rpc(stop_on_exit, json!(true)).unwrap();
        assert_eq!(method, "search.saveSettings");
        assert_eq!(payload, json!({ "stopServiceOnExit": true }));

        let stop_min = find_setting_by_id("srch-stop-min")
            .expect("srch-stop-min must exist in schema");
        assert_eq!(default_value(stop_min), json!(30));
        assert_eq!(stop_min.min_val, 1);
        assert_eq!(stop_min.max_val, 1440);

        let en = SettingsI18n::from_tag("en");
        assert_ne!(en.translate_zh(stop_on_exit.fallback_zh), stop_on_exit.fallback_zh);
        assert_ne!(en.translate_zh(stop_on_exit.desc_fallback_zh), stop_on_exit.desc_fallback_zh);
        assert_ne!(en.translate_zh(stop_min.desc_fallback_zh), stop_min.desc_fallback_zh);
    }

    #[test]
    fn general_update_mirror_schema_contract_and_i18n() {
        let def = find_setting_by_id("gen-update-mirror")
            .expect("gen-update-mirror must exist in schema");
        assert_eq!(def.page_id, "general");
        assert_eq!(def.tab_id, "");
        assert_eq!(def.level, SettingLevel::Standard);
        assert_eq!(def.kind, ControlKind::Toggle);
        assert_eq!(def.domain, "general");
        assert_eq!(def.field_path, "updateMirrorEnabled");
        assert_eq!(def.rpc_method, "general.updateSettings");
        assert_eq!(default_value(def), json!(true));

        let (method, payload) = build_domain_update_rpc(def, json!(false)).unwrap();
        assert_eq!(method, "general.updateSettings");
        assert_eq!(payload, json!({ "updateMirrorEnabled": false }));

        let en = SettingsI18n::from_tag("en");
        assert_eq!(
            en.translate_zh(def.fallback_zh),
            "Enable Official CDN Mirror for Updates"
        );
        assert_eq!(
            en.translate_zh(def.desc_fallback_zh),
            "Race Cloudflare R2 mirror against GitHub Releases for faster downloads, always verified against official SHA-256 checksums and code signatures"
        );
        let ja = SettingsI18n::from_tag("ja");
        assert_ne!(ja.translate_zh(def.fallback_zh), def.fallback_zh);
        let ar = SettingsI18n::from_tag("ar");
        assert_ne!(ar.translate_zh(def.fallback_zh), def.fallback_zh);
    }

    #[test]
    fn all_schema_settings_have_bidirectional_cpp_rpc_wiring() {
        let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(3)
            .expect("repo root");
        let main_cpp = std::fs::read_to_string(repo_root.join("src/main.cpp")).expect("src/main.cpp");
        let clip_get_pos = main_cpp.find("\"clipboard.getSettings\"").expect("clipboard.getSettings");
        let clip_upd_pos = main_cpp.find("\"clipboard.updateSettings\"").expect("clipboard.updateSettings");
        let clip_upd_end = main_cpp[clip_upd_pos + 32..]
            .find("registerHostHandler(")
            .map(|o| clip_upd_pos + 32 + o)
            .unwrap_or(main_cpp.len());
        let clip_get_blk = &main_cpp[clip_get_pos..clip_upd_pos];
        let clip_upd_blk = &main_cpp[clip_upd_pos..clip_upd_end];

        for def in SETTINGS_SCHEMA {
            if def.rpc_method == "clipboard.updateSettings" && !def.field_path.is_empty() {
                let needle = format!("\"{}\"", def.field_path);
                assert!(
                    clip_get_blk.contains(&needle),
                    "clipboard.getSettings missing schema field {}",
                    def.field_path
                );
                assert!(
                    clip_upd_blk.contains(&needle),
                    "clipboard.updateSettings missing schema field {}",
                    def.field_path
                );
            }
            if let Some(dep) = def.depends_on {
                if !dep.parent_id.is_empty() {
                    assert!(
                        find_setting_by_id(dep.parent_id).is_some(),
                        "Setting {} references missing parent_id {}",
                        def.id,
                        dep.parent_id
                    );
                }
            }
        }
    }
}
