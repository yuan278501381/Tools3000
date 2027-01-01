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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsViewMode {
    Simple,
    #[default]
    Standard,
    Advanced,
}

impl SettingsViewMode {
    #[allow(clippy::should_implement_trait)]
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

    pub const fn with_i18n_keys(
        mut self,
        label_key: &'static str,
        desc_key: &'static str,
    ) -> Self {
        self.label_key = label_key;
        self.desc_key = desc_key;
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
    // ── 系统设置 (5 页，含动作流与备份同步) ──────────────────────────────────
    PageDef { id: "general", label_key: "nav.settings", subtitle_key: "navSubtitle.general", fallback_zh: "常规设置", fallback_en: "General", sub_fallback_zh: "启动权限、外观语言、默认文件管理器与日志诊断", sub_fallback_en: "Startup, appearance, file manager & diagnostic logs", category: PageCategory::System, icon_id: "settings", tone_hex: "#64748b", requires_plugin: None },
    PageDef { id: "plugins", label_key: "nav.plugins", subtitle_key: "navSubtitle.plugins", fallback_zh: "功能模块", fallback_en: "Modules", sub_fallback_zh: "自由启用或停用各项工具模块，停用模块零后台占用并自动隐藏侧栏入口", sub_fallback_en: "Enable or disable modules freely; disabled modules hide from sidebar", category: PageCategory::System, icon_id: "boxes", tone_hex: "#6366f1", requires_plugin: None },
    PageDef { id: "hotkeys", label_key: "nav.hotkeys", subtitle_key: "navSubtitle.hotkeys", fallback_zh: "快捷键一览", fallback_en: "Shortcuts", sub_fallback_zh: "统一管理全站 38+ 条全局快捷键、单键排除应用与功能内热键", sub_fallback_en: "Manage all global shortcuts, per-hotkey exclusions & contextual keys", category: PageCategory::System, icon_id: "command", tone_hex: "#0ea5e9", requires_plugin: None },
    PageDef { id: "workflows", label_key: "", subtitle_key: "", fallback_zh: "动作流与超级面板", fallback_en: "Workflows & Super Panel", sub_fallback_zh: "自由编排 4 段式多模态动作流、静默原位翻译替换与上下文超级面板", sub_fallback_en: "Compose custom multi-step action pipelines & context-aware Super Panel", category: PageCategory::System, icon_id: "zap", tone_hex: "#8b5cf6", requires_plugin: None },
    PageDef { id: "backup", label_key: "nav.backup", subtitle_key: "navSubtitle.backup", fallback_zh: "备份与同步", fallback_en: "Backup & Sync", sub_fallback_zh: "本地备份包 (.t3kpack)、三通道云同步、端到端加密与跨设备迁移", sub_fallback_en: "Local .t3kpack bundles, 3-channel cloud sync, E2EE & migration", category: PageCategory::System, icon_id: "cloud", tone_hex: "#0ea5e9", requires_plugin: None },
    // ── 核心效率工具 (17 页，停用自动隐藏) ───────────────────────────────────
    PageDef { id: "capture", label_key: "nav.capture", subtitle_key: "navSubtitle.capture", fallback_zh: "截图与录屏", fallback_en: "Capture & Record", sub_fallback_zh: "截图输出、美化外壳、贴图分组、固定选区、录屏音频与演播室水印", sub_fallback_en: "Screenshot, beauty shell, pins, regions, recording & studio watermark", category: PageCategory::CoreTools, icon_id: "camera", tone_hex: "#f43f5e", requires_plugin: Some("capture") },
    PageDef { id: "history", label_key: "nav.history", subtitle_key: "navSubtitle.history", fallback_zh: "截图历史", fallback_en: "Capture History", sub_fallback_zh: "浏览近期截图缩略图，一键重新贴图、复制、另存或清理", sub_fallback_en: "Browse recent screenshots to pin, copy, save or remove", category: PageCategory::CoreTools, icon_id: "history", tone_hex: "#06b6d4", requires_plugin: Some("capture") },
    PageDef { id: "ocr", label_key: "nav.ocr", subtitle_key: "navSubtitle.ocr", fallback_zh: "文本识别与翻译", fallback_en: "OCR & Translate", sub_fallback_zh: "高精度离线 PP-OCRv6、三通道划词与截屏翻译及离线模型管理", sub_fallback_en: "Offline PP-OCRv6, multi-channel translation & offline model downloads", category: PageCategory::CoreTools, icon_id: "scan-text", tone_hex: "#10b981", requires_plugin: Some("capture") },
    PageDef { id: "clipboard", label_key: "nav.clipboard", subtitle_key: "navSubtitle.clipboard", fallback_zh: "历史剪贴板", fallback_en: "Clipboard History", sub_fallback_zh: "5000 条本地持久化历史、顺序粘贴队列、多屏定位与隐私保护", sub_fallback_en: "5000-item persistent history, paste queue, multi-monitor placement & privacy", category: PageCategory::CoreTools, icon_id: "clipboard-list", tone_hex: "#0ea5e9", requires_plugin: Some("clipboard") },
    PageDef { id: "gesture", label_key: "nav.gesture", subtitle_key: "navSubtitle.gesture", fallback_zh: "鼠标手势", fallback_en: "Mouse Gestures", sub_fallback_zh: "按目标管理手势规则与触发方式、自定义轨迹外观与防误触兼容", sub_fallback_en: "Scoped gesture rules, trigger pills, trail style & anti-mistouch guards", category: PageCategory::CoreTools, icon_id: "mouse", tone_hex: "#8b5cf6", requires_plugin: Some("gesture") },
    PageDef { id: "hotcorner", label_key: "nav.hotcorner", subtitle_key: "navSubtitle.hotcorner", fallback_zh: "触发角与贴边", fallback_en: "Hot Corners & Edges", sub_fallback_zh: "在屏幕四角与四条边缘通过悬停、点击或滚轮毫秒级触发动作，支持多屏独立配置", sub_fallback_en: "Trigger commands via hover, click, or scroll on screen corners and edges with per-monitor rules", category: PageCategory::CoreTools, icon_id: "monitor-up", tone_hex: "#f59e0b", requires_plugin: Some("gesture") },
    PageDef { id: "text_expander", label_key: "nav.text_expander", subtitle_key: "navSubtitle.text_expander", fallback_zh: "快捷短语", fallback_en: "Text Expander", sub_fallback_zh: "自定义缩写展开、15 枚动态宏模板、体验沙盒与密码管理器避让", sub_fallback_en: "Abbreviation snippets, 15 dynamic macros, live sandbox & privacy guard", category: PageCategory::CoreTools, icon_id: "text-cursor-input", tone_hex: "#6366f1", requires_plugin: Some("text_expander") },
    PageDef { id: "window_manager", label_key: "nav.window_manager", subtitle_key: "navSubtitle.window_manager", fallback_zh: "窗口管理", fallback_en: "Window Manager", sub_fallback_zh: "SnapZones 磁吸分屏、Workspaces 多屏工作区、Quick Switch 与窗口轻工具", sub_fallback_en: "SnapZones layouts, Workspaces snapshots, Quick Switch & window tools", category: PageCategory::CoreTools, icon_id: "layout-grid", tone_hex: "#0ea5e9", requires_plugin: Some("window_manager") },
    PageDef { id: "keyboard_remapper", label_key: "nav.keyboard_remapper", subtitle_key: "navSubtitle.keyboard_remapper", fallback_zh: "键鼠映射", fallback_en: "Key & Mouse Remap", sub_fallback_zh: "分应用键盘改键、鼠标按键/侧键映射、CapsLock 超键层与多步宏", sub_fallback_en: "Per-app keyboard & mouse/side-button remapping, CapsLock super layer & multi-step macros", category: PageCategory::CoreTools, icon_id: "keyboard-remap", tone_hex: "#8b5cf6", requires_plugin: Some("keyboard_remapper") },
    PageDef { id: "search", label_key: "nav.search", subtitle_key: "navSubtitle.search", fallback_zh: "全局搜索", fallback_en: "Instant Search", sub_fallback_zh: "行为热键、排除目录、NTFS 服务监控、内存治理与 CLI/MCP 集成", sub_fallback_en: "Search hotkeys, exclusions, NTFS service, memory tuning & CLI/MCP", category: PageCategory::CoreTools, icon_id: "search", tone_hex: "#0284c7", requires_plugin: Some("search") },
    PageDef { id: "dialog_enhancer", label_key: "nav.dialog_enhancer", subtitle_key: "navSubtitle.dialog_enhancer", fallback_zh: "对话框助手", fallback_en: "Dialog Enhancer", sub_fallback_zh: "文件对话框快捷跳转、内嵌即打即搜、工作区收藏夹与分应用路径记忆", sub_fallback_en: "File dialog quick jump, inline search, favorites & per-app memory", category: PageCategory::CoreTools, icon_id: "folder-symlink", tone_hex: "#3b82f6", requires_plugin: Some("dialog_enhancer") },
    PageDef { id: "file_locksmith", label_key: "nav.file_locksmith", subtitle_key: "navSubtitle.file_locksmith", fallback_zh: "文件占用解锁", fallback_en: "File Locksmith", sub_fallback_zh: "右键菜单集成与一键检测/解除被进程锁定的文件或目录", sub_fallback_en: "Explorer context menu integration & instant file lock inspector", category: PageCategory::CoreTools, icon_id: "lock-open", tone_hex: "#f59e0b", requires_plugin: Some("file_locksmith") },
    PageDef { id: "picasa_viewer", label_key: "nav.picasa_viewer", subtitle_key: "navSubtitle.picasa_viewer", fallback_zh: "Picasa 看图器", fallback_en: "Picasa Viewer", sub_fallback_zh: "经典浮动极速看图行为与 41 种常规/RAW/HDR 图像格式关联", sub_fallback_en: "Floating instant image viewer preferences & 41 format associations", category: PageCategory::CoreTools, icon_id: "image", tone_hex: "#f97316", requires_plugin: Some("picasa_viewer") },
    PageDef { id: "keycast", label_key: "nav.keycast", subtitle_key: "navSubtitle.keycast", fallback_zh: "按键回显", fallback_en: "Keycast", sub_fallback_zh: "演示录屏快捷键可视化、过滤策略、6 方位显示器沙盘与样式动效", sub_fallback_en: "On-screen keystroke OSD, filtering, 6-position dock & styling", category: PageCategory::CoreTools, icon_id: "keyboard", tone_hex: "#eab308", requires_plugin: Some("keycast") },
    PageDef { id: "spotlight", label_key: "nav.spotlight", subtitle_key: "navSubtitle.spotlight", fallback_zh: "聚光灯与鼠标特效", fallback_en: "Spotlight & Mouse FX", sub_fallback_zh: "演示聚光灯与电影级平滑放大、10 种点击波纹与 9 种流光轨迹", sub_fallback_en: "Presentation spotlight, smooth zoom, 10 click ripples & 9 cursor trails", category: PageCategory::CoreTools, icon_id: "sparkles", tone_hex: "#ec4899", requires_plugin: Some("spotlight") },
    PageDef { id: "todo", label_key: "", subtitle_key: "", fallback_zh: "待办清单 (To Do)", fallback_en: "To Do List", sub_fallback_zh: "可独立固定到 Windows 任务栏的纯原生本地待办应用与快速录入", sub_fallback_en: "Standalone native local To Do app pin-ready for taskbar", category: PageCategory::CoreTools, icon_id: "square-check", tone_hex: "#2563eb", requires_plugin: Some("todo") },
    PageDef { id: "remote_boost", label_key: "nav.remote_boost", subtitle_key: "navSubtitle.remote_boost", fallback_zh: "远程控制增强", fallback_en: "Remote Boost", sub_fallback_zh: "远程桌面热键隧道直通、输入法防卡死、一键急救冲刷与客户端白名单", sub_fallback_en: "RDP/ToDesk hotkey tunnel, IME sanitizer, stuck-key flush & whitelist", category: PageCategory::CoreTools, icon_id: "cast", tone_hex: "#14b8a6", requires_plugin: Some("remote_boost") },
    // ── 洞察与关于 (3 页) ────────────────────────────────────────────────────
    PageDef { id: "stats", label_key: "nav.stats", subtitle_key: "navSubtitle.stats", fallback_zh: "按键统计", fallback_en: "Key Statistics", sub_fallback_zh: "今日/历史敲击指标、周期趋势与 104/87/60 键机械键盘热力图", sub_fallback_en: "Daily & lifetime stats, trend history & keyboard heatmap", category: PageCategory::Insights, icon_id: "chart-column", tone_hex: "#22c55e", requires_plugin: None },
    PageDef { id: "performance", label_key: "nav.performance", subtitle_key: "navSubtitle.performance", fallback_zh: "性能与内存", fallback_en: "Performance & Memory", sub_fallback_zh: "实时物理内存监控、跨硬件自适应档案与 22 项按需生命周期策略", sub_fallback_en: "Live memory telemetry, adaptive hardware tier & 22 lifecycle policies", category: PageCategory::Insights, icon_id: "memory-stick", tone_hex: "#06b6d4", requires_plugin: None },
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
    // Spotlight 3 Tabs
    PageTabDef { page_id: "spotlight", id: "focus", label_zh: "聚光灯与电影放大", label_en: "Spotlight & CinemaZoom", icon_id: "sparkles" },
    PageTabDef { page_id: "spotlight", id: "annotator", label_zh: "屏幕画图与标注", label_en: "Screen Annotator", icon_id: "pencil" },
    PageTabDef { page_id: "spotlight", id: "mouse_fx", label_zh: "点击波纹与鼠标轨迹", label_en: "Ripples & Cursor Trail", icon_id: "mouse" },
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

/// 插件启用集合查找抽象（同时兼容 `&HashSet<String>`、`&[String]`、`&Vec<String>` 与 `&[&str]`）
pub trait ActivePluginLookup {
    fn contains_plugin(&self, normalized_id: &str) -> bool;
}

impl ActivePluginLookup for HashSet<String> {
    fn contains_plugin(&self, normalized_id: &str) -> bool {
        self.contains(normalized_id)
    }
}

impl ActivePluginLookup for [String] {
    fn contains_plugin(&self, normalized_id: &str) -> bool {
        self.iter().any(|s| normalize_plugin_id(s) == normalized_id)
    }
}

impl ActivePluginLookup for Vec<String> {
    fn contains_plugin(&self, normalized_id: &str) -> bool {
        self.as_slice().contains_plugin(normalized_id)
    }
}

impl ActivePluginLookup for [&str] {
    fn contains_plugin(&self, normalized_id: &str) -> bool {
        self.iter().any(|s| normalize_plugin_id(s) == normalized_id)
    }
}

/// 侧边栏可见性（向后兼容旧签名）：系统与洞察页永显；核心效率工具页严格仅在模块已启用时展示，停用即隐藏
pub fn is_page_visible_in_sidebar(page: &PageDef, active_plugins: &HashSet<String>) -> bool {
    let Some(req) = page.requires_plugin else {
        return true;
    };
    active_plugins.contains(&normalize_plugin_id(req))
}

/// 侧边栏可见性（含视图模式渐进披露）：
/// - 「性能与内存 (`performance`)」仅在 `Advanced` 模式显示于侧边栏；
/// - 核心效率工具页仅在模块已启用时展示，停用即隐藏。
pub fn is_page_visible_in_sidebar_for_mode<P: ActivePluginLookup + ?Sized>(
    page: &PageDef,
    active_plugins: &P,
    view_mode: SettingsViewMode,
) -> bool {
    if page.id == "performance" && !matches!(view_mode, SettingsViewMode::Advanced) {
        return false;
    }
    let Some(req) = page.requires_plugin else {
        return true;
    };
    active_plugins.contains_plugin(&normalize_plugin_id(req))
}

mod choices;
mod defs;
mod query;

pub use defs::SETTINGS_SCHEMA;
pub use query::*;

#[cfg(test)]
#[path = "../schema_tests.rs"]
mod tests;
