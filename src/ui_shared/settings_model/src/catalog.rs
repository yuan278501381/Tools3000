// ─────────────────────────────────────────────────────────────────────────────
// catalog.rs — Tools3000 跨页面共享领域目录单一事实源 (SSOT)
//
// 严格 1:1 对齐 C++ 后端与 WebView2 权威配置：
//   1. HOTKEY_CATALOG           — 对齐 ui/src/config/hotkeyCatalog.ts (7 域 + 全部中文译名)
//   2. BUILTIN_COMMANDS         — 对齐 ui/src/config/builtinCommands.ts & BuiltinCommandBus.h (57 项 + 5 组)
//   3. COMMON_APP_PRESETS       — 对齐 RunningWindowPicker.tsx (22 款 4 分类应用预设)
//   4. TEXT_EXPANDER_MACROS     — 对齐 src/text_expander/TextExpanderMatcher.h (30 枚真实宏与内置函数)
//   5. PICASA_FORMAT_GROUPS     — 对齐 src/viewer/src/constants.rs (41 种真实图片格式)
//   6. HOTKEY_EXCLUSION_NAMES   — 7 条支持按应用自动避让的全局热键
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;

// ═════════════════════════════════════════════════════════════════════════════
// 1. 全局热键目录 (7 域分组 + 中英文友好名称 + 优先级)
// ═════════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyDomainId {
    Core,
    PasteQueue,
    PinOcr,
    Recording,
    Dialog,
    WindowManager,
    Input,
}

#[derive(Debug, Clone, Copy)]
pub struct HotkeyDomainSpec {
    pub id: HotkeyDomainId,
    pub title_zh: &'static str,
    pub title_en: &'static str,
    pub icon: &'static str,
}

pub const HOTKEY_DOMAIN_SPECS: &[HotkeyDomainSpec] = &[
    HotkeyDomainSpec { id: HotkeyDomainId::Core, title_zh: "核心效率入口", title_en: "Core Efficiency Entry", icon: "zap" },
    HotkeyDomainSpec { id: HotkeyDomainId::PasteQueue, title_zh: "粘贴队列（顺序接力）", title_en: "Paste Queue", icon: "clipboard" },
    HotkeyDomainSpec { id: HotkeyDomainId::PinOcr, title_zh: "贴图、OCR 与翻译", title_en: "Pin, OCR & Translation", icon: "scan-text" },
    HotkeyDomainSpec { id: HotkeyDomainId::Recording, title_zh: "屏幕录制与音频场控", title_en: "Recording & Audio Control", icon: "video" },
    HotkeyDomainSpec { id: HotkeyDomainId::Dialog, title_zh: "对话框助手", title_en: "Dialog Enhancer", icon: "folder-open" },
    HotkeyDomainSpec { id: HotkeyDomainId::WindowManager, title_zh: "窗口管理 (WindowKit)", title_en: "Window Manager", icon: "layout-grid" },
    HotkeyDomainSpec { id: HotkeyDomainId::Input, title_zh: "输入与手势控制", title_en: "Input & Gesture Control", icon: "mouse" },
];

#[derive(Debug, Clone, Copy)]
pub struct HotkeyCatalogEntry {
    pub raw_name: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub domain: HotkeyDomainId,
    pub rank: u16,
    pub supports_app_exclusion: bool,
}

pub const HOTKEY_CATALOG: &[HotkeyCatalogEntry] = &[
    // Core
    HotkeyCatalogEntry { raw_name: "Screenshot", label_zh: "区域截图与标注", label_en: "Screenshot & Annotate", domain: HotkeyDomainId::Core, rank: 10, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Repeat Last Capture", label_zh: "重复上次选区截图", label_en: "Repeat Last Capture", domain: HotkeyDomainId::Core, rank: 11, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Quick Fullscreen Capture", label_zh: "静默全屏截图", label_en: "Quick Fullscreen Capture", domain: HotkeyDomainId::Core, rank: 12, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Quick Window Capture", label_zh: "静默窗口截图", label_en: "Quick Window Capture", domain: HotkeyDomainId::Core, rank: 13, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Quick Pin Capture", label_zh: "快速框选并立即贴图", label_en: "Quick Region Pin Capture", domain: HotkeyDomainId::Core, rank: 14, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Quick Copy Capture", label_zh: "快速框选并立即复制", label_en: "Quick Region Copy Capture", domain: HotkeyDomainId::Core, rank: 15, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Quick OCR Capture", label_zh: "快速框选并立即识字 (OCR)", label_en: "Quick Region OCR Capture", domain: HotkeyDomainId::Core, rank: 16, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Quick Translate Capture", label_zh: "快速框选并立即翻译", label_en: "Quick Region Translate Capture", domain: HotkeyDomainId::Core, rank: 17, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Delayed Capture", label_zh: "延时截图（倒计时截右键菜单）", label_en: "Delayed Capture (Countdown)", domain: HotkeyDomainId::Core, rank: 18, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Toggle Clipboard", label_zh: "呼出历史剪贴板", label_en: "Toggle Clipboard History", domain: HotkeyDomainId::Core, rank: 15, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Toggle Search", label_zh: "全局搜索", label_en: "Toggle Instant Search", domain: HotkeyDomainId::Core, rank: 16, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Search In Current Folder", label_zh: "在当前文件夹中搜索", label_en: "Search In Current Folder", domain: HotkeyDomainId::Core, rank: 17, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Super Panel", label_zh: "呼出超级动作面板", label_en: "Open Super Panel", domain: HotkeyDomainId::Core, rank: 18, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Open To Do", label_zh: "打开待办清单 (To Do)", label_en: "Open To Do", domain: HotkeyDomainId::Core, rank: 19, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Quick Add Todo", label_zh: "极速添加待办任务", label_en: "Quick Add To Do", domain: HotkeyDomainId::Core, rank: 20, supports_app_exclusion: true },
    // Paste Queue
    HotkeyCatalogEntry { raw_name: "Paste Queue Next", label_zh: "粘贴队列下一条", label_en: "Paste Queue Next", domain: HotkeyDomainId::PasteQueue, rank: 20, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Toggle Paste Queue Recording", label_zh: "开关粘贴队列连续录制", label_en: "Toggle Queue Recording", domain: HotkeyDomainId::PasteQueue, rank: 21, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Paste Queue Auto-Fill Tab", label_zh: "一键 Tab 连续自动填表", label_en: "Queue Auto-Fill Tab", domain: HotkeyDomainId::PasteQueue, rank: 22, supports_app_exclusion: false },
    // Pin / OCR / Translate
    HotkeyCatalogEntry { raw_name: "Pin Paste", label_zh: "剪贴板直接贴图", label_en: "Pin Clipboard to Screen", domain: HotkeyDomainId::PinOcr, rank: 30, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Pin Toggle", label_zh: "切换贴图鼠标穿透", label_en: "Toggle Pin Click-Through", domain: HotkeyDomainId::PinOcr, rank: 31, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Pin Hide All", label_zh: "一键隐藏 / 恢复全部贴图", label_en: "Hide / Show All Pins", domain: HotkeyDomainId::PinOcr, rank: 32, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Pin Arrange", label_zh: "智能整齐排列全部贴图", label_en: "Arrange All Pins", domain: HotkeyDomainId::PinOcr, rank: 33, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Pin Undo Close", label_zh: "恢复最近关闭的贴图", label_en: "Restore Last Closed Pin", domain: HotkeyDomainId::PinOcr, rank: 34, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "OCR", label_zh: "截屏文字识别 (OCR)", label_en: "Screenshot OCR", domain: HotkeyDomainId::PinOcr, rank: 35, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Translate Selection", label_zh: "划词 / 剪贴板快速翻译", label_en: "Translate Selection", domain: HotkeyDomainId::PinOcr, rank: 36, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Translate In-Place", label_zh: "无弹窗原位翻译替换选中文本", label_en: "Silent In-Place Translate", domain: HotkeyDomainId::PinOcr, rank: 37, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Convert Chinese Script", label_zh: "划词简繁互转（离线原位替换）", label_en: "Offline Chinese Script Convert", domain: HotkeyDomainId::PinOcr, rank: 38, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Open Translator", label_zh: "打开独立翻译窗口", label_en: "Open Translator Window", domain: HotkeyDomainId::PinOcr, rank: 39, supports_app_exclusion: false },
    // Recording
    HotkeyCatalogEntry { raw_name: "Record", label_zh: "区域屏幕录制", label_en: "Screen Recording", domain: HotkeyDomainId::Recording, rank: 40, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Quick Fullscreen Record", label_zh: "一键全屏速录", label_en: "Quick Fullscreen Record", domain: HotkeyDomainId::Recording, rank: 41, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Record Pause", label_zh: "录屏暂停 / 继续", label_en: "Pause / Resume Recording", domain: HotkeyDomainId::Recording, rank: 42, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Record Snapshot", label_zh: "录屏途中无损抓帧", label_en: "Recording Snapshot", domain: HotkeyDomainId::Recording, rank: 43, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Mute System Audio", label_zh: "录屏期静音电脑声音", label_en: "Mute System Audio", domain: HotkeyDomainId::Recording, rank: 44, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Mute Microphone", label_zh: "录屏期静音麦克风", label_en: "Mute Microphone", domain: HotkeyDomainId::Recording, rank: 45, supports_app_exclusion: false },
    // Dialog
    HotkeyCatalogEntry { raw_name: "Dialog Quick Jump", label_zh: "文件对话框快捷跳转菜单", label_en: "Dialog Quick Jump", domain: HotkeyDomainId::Dialog, rank: 50, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Dialog Inline Search", label_zh: "文件对话框内嵌路径搜索", label_en: "Dialog Inline Search", domain: HotkeyDomainId::Dialog, rank: 51, supports_app_exclusion: false },
    // WindowManager
    HotkeyCatalogEntry { raw_name: "WindowKit: Open Layout Editor", label_zh: "打开 SnapZones 布局编辑器", label_en: "Open SnapZones Layout Editor", domain: HotkeyDomainId::WindowManager, rank: 60, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Open Workspace Hub", label_zh: "呼出 Workspaces 工作区中枢", label_en: "Open Workspace Hub", domain: HotkeyDomainId::WindowManager, rank: 61, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Open Quick Switch", label_zh: "呼出 Quick Switch 窗口速切", label_en: "Open Quick Switch", domain: HotkeyDomainId::WindowManager, rank: 62, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Move Next Zone", label_zh: "移至下一个分屏分区", label_en: "Move Window to Next Zone", domain: HotkeyDomainId::WindowManager, rank: 63, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Move Prev Zone", label_zh: "移至上一个分屏分区", label_en: "Move Window to Previous Zone", domain: HotkeyDomainId::WindowManager, rank: 64, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Restore From Zone", label_zh: "脱离分区并恢复原始尺寸", label_en: "Restore Window from Zone", domain: HotkeyDomainId::WindowManager, rank: 65, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Move Next Monitor", label_zh: "跨屏移至下一显示器", label_en: "Move Window to Next Monitor", domain: HotkeyDomainId::WindowManager, rank: 66, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Rescue Offscreen", label_zh: "救援屏外失踪窗口", label_en: "Rescue Offscreen Windows", domain: HotkeyDomainId::WindowManager, rank: 67, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Toggle Always on Top", label_zh: "切换当前窗口置顶", label_en: "Toggle Window Always on Top", domain: HotkeyDomainId::WindowManager, rank: 68, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Minimize To Tray", label_zh: "收纳当前窗口到系统托盘", label_en: "Minimize Window to Tray", domain: HotkeyDomainId::WindowManager, rank: 69, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Restore All Tray", label_zh: "还原全部托盘收纳窗口", label_en: "Restore All Tray Windows", domain: HotkeyDomainId::WindowManager, rank: 70, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Opacity Up", label_zh: "增加窗口不透明度", label_en: "Increase Window Opacity", domain: HotkeyDomainId::WindowManager, rank: 71, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Opacity Down", label_zh: "降低窗口不透明度", label_en: "Decrease Window Opacity", domain: HotkeyDomainId::WindowManager, rank: 72, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "WindowKit: Opacity Reset", label_zh: "恢复窗口 100% 不透明", label_en: "Reset Window Opacity", domain: HotkeyDomainId::WindowManager, rank: 73, supports_app_exclusion: false },
    // Input & Gesture
    HotkeyCatalogEntry { raw_name: "Toggle Spotlight", label_zh: "聚光灯 / 平滑放大触发键", label_en: "Toggle Spotlight / Zoom", domain: HotkeyDomainId::Input, rank: 80, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Toggle Screen Annotator", label_zh: "屏幕实时画图 / 标注", label_en: "Toggle Screen Drawing", domain: HotkeyDomainId::Input, rank: 81, supports_app_exclusion: true },
    HotkeyCatalogEntry { raw_name: "Toggle Keycast", label_zh: "快速开关按键回显", label_en: "Toggle Keycast HUD", domain: HotkeyDomainId::Input, rank: 82, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Pause Gestures", label_zh: "暂停 / 恢复鼠标手势", label_en: "Pause / Resume Gestures", domain: HotkeyDomainId::Input, rank: 83, supports_app_exclusion: false },
    HotkeyCatalogEntry { raw_name: "Toggle Gestures", label_zh: "暂停 / 恢复鼠标手势", label_en: "Toggle Mouse Gestures", domain: HotkeyDomainId::Input, rank: 84, supports_app_exclusion: false },
];

pub fn resolve_hotkey_display_name(raw_name: &str, is_zh: bool) -> String {
    if let Some(entry) = HOTKEY_CATALOG.iter().find(|e| e.raw_name == raw_name) {
        return if is_zh { entry.label_zh } else { entry.label_en }.to_string();
    }
    if let Some(rest) = raw_name.strip_prefix("WindowKit: Layout Hotkey ") {
        let digit = rest.trim();
        return if is_zh {
            format!("快切 SnapZones 分屏布局 #{digit}")
        } else {
            format!("Apply SnapZones Layout #{digit}")
        };
    }
    raw_name.to_string()
}

/// 通过 `SettingsI18n` 解析多语言全局热键显示名（支持 16 语种词典 + 英文回退 + RTL BiDi 隔离）
pub fn resolve_hotkey_display_name_i18n(
    raw_name: &str,
    i18n: &crate::i18n::SettingsI18n,
) -> String {
    if let Some(entry) = HOTKEY_CATALOG.iter().find(|e| e.raw_name == raw_name) {
        return i18n.t_or_bilingual("", entry.label_zh, entry.label_en);
    }
    if let Some(rest) = raw_name.strip_prefix("WindowKit: Layout Hotkey ") {
        let digit = rest.trim();
        let tmpl = i18n.t_or_bilingual(
            "",
            "快切 SnapZones 分屏布局 #{{num}}",
            "Apply SnapZones Layout #{{num}}",
        );
        return crate::i18n::format_interpolated(&tmpl, &[("num", digit)], i18n.rtl);
    }
    raw_name.to_string()
}

pub fn classify_hotkey_domain_and_rank(raw_name: &str) -> (HotkeyDomainId, u16) {
    if let Some(entry) = HOTKEY_CATALOG.iter().find(|e| e.raw_name == raw_name) {
        return (entry.domain, entry.rank);
    }
    if let Some(rest) = raw_name.strip_prefix("WindowKit: Layout Hotkey ") {
        let d = rest.trim().parse::<u16>().unwrap_or(9);
        return (HotkeyDomainId::WindowManager, 500 + d);
    }
    if raw_name.starts_with("WindowKit:") {
        return (HotkeyDomainId::WindowManager, 490);
    }
    (HotkeyDomainId::Input, 999)
}

pub fn hotkey_supports_app_exclusion(raw_name: &str) -> bool {
    // 后端 HotkeyManager::setHotkeyAppExclusions 原生支持全部已注册全局热键的按应用动态避让，
    // 不再人为限制仅 7 条，确保用户在任意热键旁都可按需配置防冲突避让应用。
    !raw_name.trim().is_empty()
}

/// 截图与贴图域全局快捷键出厂默认绑定对照表（1:1 对齐 C++ `PluginEntry.cpp` 注册契约，供离线/托盘键帽兜底与冲突自检）
pub const CAPTURE_DEFAULT_HOTKEYS: &[(&str, &str)] = &[
    ("Screenshot", "F1"),
    ("Repeat Last Capture", "Shift+F1"),
    ("Quick Fullscreen Capture", ""),
    ("Quick Window Capture", ""),
    ("Quick Pin Capture", ""),
    ("Quick Copy Capture", ""),
    ("Quick OCR Capture", ""),
    ("Quick Translate Capture", ""),
    ("Delayed Capture", ""),
    ("Pin Paste", "F3"),
    ("Pin Undo Close", "Shift+F3"),
    ("Pin Toggle", "Ctrl+Alt+Shift+X"),
    ("Pin Hide All", "Ctrl+Alt+Shift+H"),
    ("Pin Arrange", "Ctrl+Alt+Shift+G"),
    ("OCR", "Alt+Shift+O"),
    ("Open Translator", "Alt+Shift+T"),
    ("Record", "Alt+Shift+R"),
    ("Quick Fullscreen Record", ""),
];

pub fn default_capture_hotkey(raw_name: &str) -> Option<&'static str> {
    CAPTURE_DEFAULT_HOTKEYS
        .iter()
        .find(|(name, _)| *name == raw_name)
        .map(|(_, sc)| *sc)
}

// ═════════════════════════════════════════════════════════════════════════════
// 2. 全量 62 项内置命令目录 (严格 1:1 对齐 BuiltinCommandBus.h 索引 0..61)
// ═════════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinCmdGroup {
    Window,
    WindowKit,
    Tools,
    Media,
    System,
}

impl BuiltinCmdGroup {
    pub fn label(self, is_zh: bool) -> &'static str {
        match (self, is_zh) {
            (Self::Window, true) => "窗口与标签页",
            (Self::Window, false) => "Window & Tabs",
            (Self::WindowKit, true) => "窗口管理 (WindowKit)",
            (Self::WindowKit, false) => "Window Manager",
            (Self::Tools, true) => "Tools3000 快捷能力",
            (Self::Tools, false) => "Tools3000 Actions",
            (Self::Media, true) => "媒体、音量与亮度",
            (Self::Media, false) => "Media & Audio",
            (Self::System, true) => "系统与虚拟桌面",
            (Self::System, false) => "System & Desktop",
        }
    }
}

pub const BUILTIN_CMD_GROUP_ORDER: &[BuiltinCmdGroup] = &[
    BuiltinCmdGroup::Window,
    BuiltinCmdGroup::WindowKit,
    BuiltinCmdGroup::Tools,
    BuiltinCmdGroup::Media,
    BuiltinCmdGroup::System,
];

#[derive(Debug, Clone, Copy)]
pub struct BuiltinCmdSpec {
    pub index: usize,
    pub group: BuiltinCmdGroup,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub keywords: &'static str,
    pub deprecated: bool,
}

pub const BUILTIN_COMMANDS: &[BuiltinCmdSpec] = &[
    BuiltinCmdSpec { index: 0, group: BuiltinCmdGroup::Window, label_zh: "关闭窗口", label_en: "Close Window", keywords: "close exit window guanbi chuangkou", deprecated: false },
    BuiltinCmdSpec { index: 1, group: BuiltinCmdGroup::Window, label_zh: "关闭当前标签页", label_en: "Close Tab", keywords: "close tab guanbi biaoqianye", deprecated: false },
    BuiltinCmdSpec { index: 2, group: BuiltinCmdGroup::Window, label_zh: "最大化 / 还原窗口", label_en: "Maximize / Restore", keywords: "maximize restore zuidahua huanyuan", deprecated: false },
    BuiltinCmdSpec { index: 3, group: BuiltinCmdGroup::Window, label_zh: "最小化窗口", label_en: "Minimize Window", keywords: "minimize hide zuixiaohua", deprecated: false },
    BuiltinCmdSpec { index: 4, group: BuiltinCmdGroup::Window, label_zh: "还原窗口", label_en: "Restore Window", keywords: "restore unminimize huanyuan", deprecated: false },
    BuiltinCmdSpec { index: 5, group: BuiltinCmdGroup::System, label_zh: "显示桌面 (老板键)", label_en: "Show Desktop", keywords: "desktop boss key xianshizhuomian laobanjian", deprecated: false },
    BuiltinCmdSpec { index: 6, group: BuiltinCmdGroup::System, label_zh: "切换虚拟桌面", label_en: "Switch Desktop", keywords: "switch desktop qiehuan", deprecated: true },
    BuiltinCmdSpec { index: 7, group: BuiltinCmdGroup::System, label_zh: "任务视图 (Win+Tab)", label_en: "Task View", keywords: "task view renwushitu", deprecated: false },
    BuiltinCmdSpec { index: 8, group: BuiltinCmdGroup::System, label_zh: "锁定屏幕", label_en: "Lock Screen", keywords: "lock screen suoping", deprecated: false },
    BuiltinCmdSpec { index: 9, group: BuiltinCmdGroup::Tools, label_zh: "暂停 / 恢复手势", label_en: "Pause / Resume Gestures", keywords: "pause gesture zanting shoushi", deprecated: false },
    BuiltinCmdSpec { index: 10, group: BuiltinCmdGroup::Tools, label_zh: "区域截图", label_en: "Take Screenshot", keywords: "screenshot capture jietu jieping", deprecated: false },
    BuiltinCmdSpec { index: 11, group: BuiltinCmdGroup::Tools, label_zh: "屏幕录制", label_en: "Screen Record", keywords: "record video gif luping", deprecated: false },
    BuiltinCmdSpec { index: 12, group: BuiltinCmdGroup::Window, label_zh: "恢复已关闭标签页", label_en: "Reopen Closed Tab", keywords: "reopen restore tab huifu biaoqianye", deprecated: false },
    BuiltinCmdSpec { index: 13, group: BuiltinCmdGroup::Window, label_zh: "切换窗口置顶", label_en: "Toggle Always on Top", keywords: "pin topmost zhiding", deprecated: false },
    BuiltinCmdSpec { index: 14, group: BuiltinCmdGroup::Window, label_zh: "切换窗口半透明", label_en: "Toggle Transparency", keywords: "opacity transparency alpha touming", deprecated: false },
    BuiltinCmdSpec { index: 15, group: BuiltinCmdGroup::Tools, label_zh: "网页搜索选中文字", label_en: "Web Search Selection", keywords: "web search google bing baidu wangyesousuo", deprecated: false },
    BuiltinCmdSpec { index: 16, group: BuiltinCmdGroup::Tools, label_zh: "呼出全局搜索", label_en: "Instant Search", keywords: "quick search miaosou sousuo", deprecated: false },
    BuiltinCmdSpec { index: 17, group: BuiltinCmdGroup::Tools, label_zh: "轮盘菜单（已下线）", label_en: "Radial Menu (Legacy)", keywords: "radial menu", deprecated: true },
    BuiltinCmdSpec { index: 18, group: BuiltinCmdGroup::Tools, label_zh: "剪贴板直接贴图", label_en: "Paste as Pin", keywords: "pin paste tietu", deprecated: false },
    BuiltinCmdSpec { index: 19, group: BuiltinCmdGroup::Media, label_zh: "下一曲", label_en: "Next Track", keywords: "media next xiayiqu qiege", deprecated: false },
    BuiltinCmdSpec { index: 20, group: BuiltinCmdGroup::Media, label_zh: "上一曲", label_en: "Previous Track", keywords: "media prev shangyiqu qiege", deprecated: false },
    BuiltinCmdSpec { index: 21, group: BuiltinCmdGroup::Media, label_zh: "播放 / 暂停媒体", label_en: "Play / Pause", keywords: "media play pause bofang zanting", deprecated: false },
    BuiltinCmdSpec { index: 22, group: BuiltinCmdGroup::Media, label_zh: "调高系统音量", label_en: "Volume Up", keywords: "volume up yinliang jia", deprecated: false },
    BuiltinCmdSpec { index: 23, group: BuiltinCmdGroup::Media, label_zh: "调低系统音量", label_en: "Volume Down", keywords: "volume down yinliang jian", deprecated: false },
    BuiltinCmdSpec { index: 24, group: BuiltinCmdGroup::Media, label_zh: "系统静音切换", label_en: "Volume Mute", keywords: "volume mute jingyin", deprecated: false },
    BuiltinCmdSpec { index: 25, group: BuiltinCmdGroup::System, label_zh: "上一个虚拟桌面", label_en: "Previous Virtual Desktop", keywords: "prev virtual desktop shangyige xunizhuomian", deprecated: false },
    BuiltinCmdSpec { index: 26, group: BuiltinCmdGroup::System, label_zh: "下一个虚拟桌面", label_en: "Next Virtual Desktop", keywords: "next virtual desktop xiayige xunizhuomian", deprecated: false },
    BuiltinCmdSpec { index: 27, group: BuiltinCmdGroup::System, label_zh: "发送 Delete 键", label_en: "Delete Key", keywords: "delete del shanchu", deprecated: false },
    BuiltinCmdSpec { index: 28, group: BuiltinCmdGroup::System, label_zh: "发送 Backspace 键", label_en: "Backspace Key", keywords: "backspace tuige", deprecated: false },
    BuiltinCmdSpec { index: 29, group: BuiltinCmdGroup::Media, label_zh: "调高屏幕亮度", label_en: "Brightness Up", keywords: "brightness up liangdu tiaoliang", deprecated: false },
    BuiltinCmdSpec { index: 30, group: BuiltinCmdGroup::Media, label_zh: "调低屏幕亮度", label_en: "Brightness Down", keywords: "brightness down liangdu tiaoan", deprecated: false },
    BuiltinCmdSpec { index: 31, group: BuiltinCmdGroup::Tools, label_zh: "划词快速翻译", label_en: "Quick Translate", keywords: "translate fanyi huacifanyi", deprecated: false },
    BuiltinCmdSpec { index: 32, group: BuiltinCmdGroup::WindowKit, label_zh: "移至下一个分屏分区", label_en: "Move to Next Snap Zone", keywords: "snap zone next fenqu fenping", deprecated: false },
    BuiltinCmdSpec { index: 33, group: BuiltinCmdGroup::WindowKit, label_zh: "移至上一个分屏分区", label_en: "Move to Prev Snap Zone", keywords: "snap zone prev fenqu fenping", deprecated: false },
    BuiltinCmdSpec { index: 34, group: BuiltinCmdGroup::WindowKit, label_zh: "脱离分区恢复原尺寸", label_en: "Restore from Snap Zone", keywords: "restore unsnap tuoli fenqu", deprecated: false },
    BuiltinCmdSpec { index: 35, group: BuiltinCmdGroup::WindowKit, label_zh: "移至下一显示器", label_en: "Move to Next Monitor", keywords: "next monitor kuaping xianshiqi", deprecated: false },
    BuiltinCmdSpec { index: 36, group: BuiltinCmdGroup::WindowKit, label_zh: "最小化到系统托盘", label_en: "Minimize to System Tray", keywords: "minimize tray shouna tuopan", deprecated: false },
    BuiltinCmdSpec { index: 37, group: BuiltinCmdGroup::WindowKit, label_zh: "呼出 Quick Switch 切窗", label_en: "Open Quick Switch", keywords: "quick switch alt tab qiechuang", deprecated: false },
    BuiltinCmdSpec { index: 38, group: BuiltinCmdGroup::WindowKit, label_zh: "打开分屏布局编辑器", label_en: "Open Layout Editor", keywords: "layout editor snap zones buju", deprecated: false },
    BuiltinCmdSpec { index: 39, group: BuiltinCmdGroup::WindowKit, label_zh: "应用指定分屏布局", label_en: "Apply Snap Layout", keywords: "apply layout qiehuan buju", deprecated: false },
    BuiltinCmdSpec { index: 40, group: BuiltinCmdGroup::WindowKit, label_zh: "启动指定工作区", label_en: "Launch Workspace", keywords: "launch workspace gongzuoqu", deprecated: false },
    BuiltinCmdSpec { index: 41, group: BuiltinCmdGroup::WindowKit, label_zh: "实时捕获新工作区", label_en: "Capture Workspace", keywords: "capture workspace buhuo gongzuoqu", deprecated: false },
    BuiltinCmdSpec { index: 42, group: BuiltinCmdGroup::WindowKit, label_zh: "还原全部托盘窗口", label_en: "Restore All Tray Windows", keywords: "restore all tray huanyuan tuopan", deprecated: false },
    BuiltinCmdSpec { index: 43, group: BuiltinCmdGroup::WindowKit, label_zh: "救援屏外失踪窗口", label_en: "Rescue Offscreen Windows", keywords: "rescue offscreen zhaohui liping", deprecated: false },
    BuiltinCmdSpec { index: 44, group: BuiltinCmdGroup::Media, label_zh: "调高当前应用音量", label_en: "App Volume Up", keywords: "app volume up yingyong yinliang jia", deprecated: false },
    BuiltinCmdSpec { index: 45, group: BuiltinCmdGroup::Media, label_zh: "调低当前应用音量", label_en: "App Volume Down", keywords: "app volume down yingyong yinliang jian", deprecated: false },
    BuiltinCmdSpec { index: 46, group: BuiltinCmdGroup::Media, label_zh: "静音当前应用", label_en: "Mute Current App", keywords: "app volume mute yingyong jingyin", deprecated: false },
    BuiltinCmdSpec { index: 47, group: BuiltinCmdGroup::System, label_zh: "打开开始菜单", label_en: "Open Start Menu", keywords: "start menu win kaishicaidan", deprecated: false },
    BuiltinCmdSpec { index: 48, group: BuiltinCmdGroup::Window, label_zh: "滚动到页面顶部", label_en: "Scroll to Top", keywords: "scroll top home dingbu gunding", deprecated: false },
    BuiltinCmdSpec { index: 49, group: BuiltinCmdGroup::Window, label_zh: "滚动到页面底部", label_en: "Scroll to Bottom", keywords: "scroll bottom end dibu gundi", deprecated: false },
    BuiltinCmdSpec { index: 50, group: BuiltinCmdGroup::Tools, label_zh: "在当前应用中禁用手势", label_en: "Disable Gestures for Current App", keywords: "disable gesture blacklist miandarao heimingdan", deprecated: false },
    BuiltinCmdSpec { index: 51, group: BuiltinCmdGroup::Tools, label_zh: "静默原位翻译替换", label_en: "Translate In-Place", keywords: "translate inplace replace fanyi yuanwei", deprecated: false },
    BuiltinCmdSpec { index: 52, group: BuiltinCmdGroup::Tools, label_zh: "打开上下文超级面板", label_en: "Open Super Panel", keywords: "super panel menu chaojimianban mianban", deprecated: false },
    BuiltinCmdSpec { index: 53, group: BuiltinCmdGroup::Tools, label_zh: "框选区域 OCR 识字", label_en: "Region OCR", keywords: "ocr region capture text shizi wenzishibie", deprecated: false },
    BuiltinCmdSpec { index: 54, group: BuiltinCmdGroup::Tools, label_zh: "框选区域原位译图", label_en: "Region Translate", keywords: "translate region capture image yitu fanyi", deprecated: false },
    BuiltinCmdSpec { index: 55, group: BuiltinCmdGroup::Tools, label_zh: "执行自定义动作流", label_en: "Execute Workflow", keywords: "workflow pipeline action dongzuoliu", deprecated: false },
    BuiltinCmdSpec { index: 56, group: BuiltinCmdGroup::Tools, label_zh: "打开待办清单", label_en: "Open To Do", keywords: "todo task list daiban qingdan", deprecated: false },
    BuiltinCmdSpec { index: 57, group: BuiltinCmdGroup::Tools, label_zh: "屏幕实时画图与标注", label_en: "Screen Drawing & Live Annotation", keywords: "screen draw annotator whiteboard huatu biaozhu huaban", deprecated: false },
    BuiltinCmdSpec { index: 58, group: BuiltinCmdGroup::Tools, label_zh: "离线简繁互转", label_en: "Convert Chinese Script", keywords: "chinese simplified traditional opencc jianfan fantizi jiantizi", deprecated: false },
    BuiltinCmdSpec { index: 59, group: BuiltinCmdGroup::Tools, label_zh: "一步框选 OCR 并复制", label_en: "One-Step Region OCR & Copy", keywords: "ocr copy clipboard silent capture region shizi fuzhi yibukuangxuan jianqieban", deprecated: false },
    BuiltinCmdSpec { index: 60, group: BuiltinCmdGroup::Tools, label_zh: "画框即截图（按手势轨迹预选）", label_en: "Draw-to-Select Screenshot", keywords: "screenshot capture draw box bounds gesture spatial huakuang jietu", deprecated: false },
    BuiltinCmdSpec { index: 61, group: BuiltinCmdGroup::Tools, label_zh: "画框无感 OCR 并复制（按手势轨迹）", label_en: "Draw-to-OCR Silent Copy", keywords: "ocr copy clipboard silent draw box bounds gesture spatial huakuang shizi wugan fuzhi", deprecated: false },
    BuiltinCmdSpec { index: 62, group: BuiltinCmdGroup::System, label_zh: "切换桌面图标", label_en: "Toggle Desktop Icons", keywords: "desktop icons show hide toggle zhuomian tubiao yincang xianshi", deprecated: false },
];

pub const TR_ZH_CONVERT_PROFILE_CHOICES: &[crate::schema::ChoiceOption] = &[
    crate::schema::ChoiceOption { value: "standard", label_key: "", fallback_zh: "OpenCC 标准繁简 (s2t / t2s)", fallback_en: "OpenCC Standard (s2t / t2s)" },
    crate::schema::ChoiceOption { value: "tw", label_key: "", fallback_zh: "台湾正体字形 (s2tw / tw2s)", fallback_en: "Taiwan Standard (s2tw / tw2s)" },
    crate::schema::ChoiceOption { value: "tw_phrases", label_key: "", fallback_zh: "台湾正体 + 惯用词 (s2twp / tw2sp)", fallback_en: "Taiwan + Regional Phrases (s2twp / tw2sp)" },
    crate::schema::ChoiceOption { value: "hk", label_key: "", fallback_zh: "香港繁体字形 (s2hk / hk2s)", fallback_en: "Hong Kong Standard (s2hk / hk2s)" },
];

pub fn builtin_command_label(index: usize, is_zh: bool) -> &'static str {
    BUILTIN_COMMANDS
        .get(index)
        .map(|c| if is_zh { c.label_zh } else { c.label_en })
        .unwrap_or(if is_zh { "内置命令" } else { "Built-in Command" })
}

pub fn is_window_management_command(index: usize) -> bool {
    matches!(index, 0 | 2 | 3 | 4 | 13 | 14 | 32 | 33 | 34 | 35 | 36)
}

pub fn filter_builtin_commands(
    query: &str,
    group_filter: Option<BuiltinCmdGroup>,
) -> Vec<&'static BuiltinCmdSpec> {
    let q = query.trim().to_ascii_lowercase();
    BUILTIN_COMMANDS
        .iter()
        .filter(|c| !c.deprecated)
        .filter(|c| group_filter.is_none_or(|g| c.group == g))
        .filter(|c| {
            if q.is_empty() {
                return true;
            }
            c.label_zh.to_ascii_lowercase().contains(&q)
                || c.label_en.to_ascii_lowercase().contains(&q)
                || c.keywords.contains(&q)
                || c.index.to_string() == q
        })
        .collect()
}

// ═════════════════════════════════════════════════════════════════════════════
// 3. 22 款 4 分类常见软件预设 (与 RunningWindowPicker.tsx 1:1 对齐)
// ═════════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Copy)]
pub struct AppPresetSpec {
    pub category: &'static str,
    pub label: &'static str,
    pub process: &'static str,
}

pub const COMMON_APP_PRESETS: &[AppPresetSpec] = &[
    // 浏览器与效率
    AppPresetSpec { category: "浏览器", label: "Chrome", process: "chrome.exe" },
    AppPresetSpec { category: "浏览器", label: "Edge", process: "msedge.exe" },
    AppPresetSpec { category: "浏览器", label: "Firefox", process: "firefox.exe" },
    AppPresetSpec { category: "浏览器", label: "Brave", process: "brave.exe" },
    AppPresetSpec { category: "办公沟通", label: "微信", process: "Weixin.exe;WeChat.exe" },
    AppPresetSpec { category: "办公沟通", label: "QQ", process: "QQ.exe" },
    AppPresetSpec { category: "办公沟通", label: "WPS Office", process: "wps.exe;et.exe;wpp.exe" },
    AppPresetSpec { category: "办公沟通", label: "Microsoft Office", process: "WINWORD.EXE;EXCEL.EXE;POWERPNT.EXE" },
    // 编码与终端
    AppPresetSpec { category: "开发工具", label: "VS Code", process: "Code.exe" },
    AppPresetSpec { category: "开发工具", label: "Cursor", process: "Cursor.exe" },
    AppPresetSpec { category: "开发工具", label: "JetBrains IDE", process: "idea64.exe;clion64.exe;pycharm64.exe;webstorm64.exe;rustrover64.exe" },
    AppPresetSpec { category: "开发工具", label: "Windows Terminal", process: "WindowsTerminal.exe" },
    // 创意设计 / 3D / CAD
    AppPresetSpec { category: "设计建模", label: "Photoshop", process: "Photoshop.exe" },
    AppPresetSpec { category: "设计建模", label: "Blender", process: "blender.exe" },
    AppPresetSpec { category: "设计建模", label: "AutoCAD", process: "acad.exe" },
    AppPresetSpec { category: "设计建模", label: "SolidWorks", process: "SLDWORKS.exe" },
    AppPresetSpec { category: "设计建模", label: "Figma", process: "Figma.exe" },
    // 常见游戏
    AppPresetSpec { category: "热门游戏", label: "CS2", process: "cs2.exe" },
    AppPresetSpec { category: "热门游戏", label: "Valorant", process: "VALORANT-Win64-Shipping.exe" },
    AppPresetSpec { category: "热门游戏", label: "英雄联盟", process: "League of Legends.exe" },
    AppPresetSpec { category: "热门游戏", label: "原神", process: "YuanShen.exe" },
    AppPresetSpec { category: "热门游戏", label: "黑神话 / Steam", process: "b1-Win64-Shipping.exe;steam.exe" },
];

/// 返回常见应用预设分类对应的英文名称（供非中文语种多语言回退）
pub fn app_preset_category_en(cat_zh: &str) -> &'static str {
    match cat_zh {
        "浏览器" => "Browsers",
        "办公沟通" => "Office & Chat",
        "开发工具" => "Developer Tools",
        "设计建模" => "Design & 3D / CAD",
        "热门游戏" => "Popular Games",
        _ => "Applications",
    }
}

/// 返回常见应用预设标签对应的英文名称（拉丁品牌名原样透传）
pub fn app_preset_label_en(label_zh: &str) -> &str {
    match label_zh {
        "微信" => "WeChat",
        "英雄联盟" => "League of Legends",
        "原神" => "Genshin Impact",
        "黑神话 / Steam" => "Black Myth / Steam",
        other => other,
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// 4. 快捷短语 30 枚 100% 真实有效动态宏与内置函数 (对齐 TextExpanderMatcher.h)
// ═════════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Copy)]
pub struct TextExpanderMacroSpec {
    pub group: &'static str,
    pub token: &'static str,
    pub label: &'static str,
    pub sample: &'static str,
}

pub const TEXT_EXPANDER_MACRO_GROUPS: &[&str] = &[
    "日期时间",
    "日期片段与格式",
    "剪贴板与光标",
    "开发与系统",
];

pub const REAL_TEXT_EXPANDER_MACROS: &[TextExpanderMacroSpec] = &[
    // 日期时间 (9)
    TextExpanderMacroSpec { group: "日期时间", token: "{{date}}", label: "标准日期", sample: "2026-12-18" },
    TextExpanderMacroSpec { group: "日期时间", token: "{{date_compact}}", label: "紧凑日期", sample: "20261218" },
    TextExpanderMacroSpec { group: "日期时间", token: "{{date_slash}}", label: "斜杠日期", sample: "2026/12/18" },
    TextExpanderMacroSpec { group: "日期时间", token: "{{time}}", label: "时分", sample: "09:30" },
    TextExpanderMacroSpec { group: "日期时间", token: "{{time_sec}}", label: "时分秒", sample: "09:30:00" },
    TextExpanderMacroSpec { group: "日期时间", token: "{{datetime}}", label: "日期时间", sample: "2026-12-18 09:30" },
    TextExpanderMacroSpec { group: "日期时间", token: "{{weekday}}", label: "星期", sample: "Friday" },
    TextExpanderMacroSpec { group: "日期时间", token: "{{date+1d}}", label: "明天日期", sample: "2026-12-19" },
    TextExpanderMacroSpec { group: "日期时间", token: "{{date-1d}}", label: "昨天日期", sample: "2026-12-17" },
    // 日期片段与格式 (13)
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{year}}", label: "4位年份", sample: "2026" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{year2}}", label: "2位年份", sample: "26" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{month}}", label: "补零月份", sample: "12" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{month_num}}", label: "月份数字", sample: "12" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{day}}", label: "补零日期", sample: "18" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{day_num}}", label: "日期数字", sample: "18" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{hour}}", label: "24小时", sample: "09" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{minute}}", label: "分钟", sample: "30" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{second}}", label: "秒", sample: "00" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{quarter}}", label: "季度", sample: "Q4" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{week}}", label: "ISO 周数", sample: "W51" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{date:YYYY年MM月DD日}}", label: "自定义日期格式", sample: "2026年12月18日" },
    TextExpanderMacroSpec { group: "日期片段与格式", token: "{{date:YYYY/MM}}", label: "年月格式", sample: "2026/12" },
    // 剪贴板与光标 (5)
    TextExpanderMacroSpec { group: "剪贴板与光标", token: "{{clipboard}}", label: "剪贴板原文", sample: "<剪贴板文本>" },
    TextExpanderMacroSpec { group: "剪贴板与光标", token: "{{clipboard_trim}}", label: "去首尾空格剪贴板", sample: "<去空格文本>" },
    TextExpanderMacroSpec { group: "剪贴板与光标", token: "{{upper:clipboard}}", label: "剪贴板转大写", sample: "<UPPERCASE>" },
    TextExpanderMacroSpec { group: "剪贴板与光标", token: "{{lower:clipboard}}", label: "剪贴板转小写", sample: "<lowercase>" },
    TextExpanderMacroSpec { group: "剪贴板与光标", token: "{{cursor}}", label: "展开后光标落点", sample: "|" },
    // 开发与系统 (3)
    TextExpanderMacroSpec { group: "开发与系统", token: "{{uuid}}", label: "随机 UUID v4", sample: "550e8400-e29b-41d4-a716-446655440000" },
    TextExpanderMacroSpec { group: "开发与系统", token: "{{timestamp}}", label: "Unix 秒戳", sample: "1797184943" },
    TextExpanderMacroSpec { group: "开发与系统", token: "{{user}}", label: "Windows 用户名", sample: "User" },
];

/// 返回快捷短语宏分组对应的英文名称
pub fn text_expander_macro_group_en(group_zh: &str) -> &'static str {
    match group_zh {
        "日期时间" => "Date & Time",
        "日期片段与格式" => "Date Parts & Format",
        "剪贴板与光标" => "Clipboard & Cursor",
        "开发与系统" => "Dev & System",
        _ => "Macros",
    }
}

/// 返回快捷短语宏说明与示例的英文对应文案
pub fn text_expander_macro_en(token: &str) -> (&'static str, &'static str) {
    match token {
        "{{date}}" => ("Standard Date", "2026-12-18"),
        "{{date_compact}}" => ("Compact Date", "20261218"),
        "{{date_slash}}" => ("Slash Date", "2026/12/18"),
        "{{time}}" => ("Hours & Minutes", "09:30"),
        "{{time_sec}}" => ("Time with Seconds", "09:30:00"),
        "{{datetime}}" => ("Date & Time", "2026-12-18 09:30"),
        "{{weekday}}" => ("Weekday", "Friday"),
        "{{date+1d}}" => ("Tomorrow", "2026-12-19"),
        "{{date-1d}}" => ("Yesterday", "2026-12-17"),
        "{{year}}" => ("4-Digit Year", "2026"),
        "{{year2}}" => ("2-Digit Year", "26"),
        "{{month}}" => ("Zero-Padded Month", "12"),
        "{{month_num}}" => ("Month Number", "12"),
        "{{day}}" => ("Zero-Padded Day", "18"),
        "{{day_num}}" => ("Day Number", "18"),
        "{{hour}}" => ("Hour (24h)", "09"),
        "{{minute}}" => ("Minute", "30"),
        "{{second}}" => ("Second", "00"),
        "{{quarter}}" => ("Quarter", "Q4"),
        "{{week}}" => ("ISO Week", "W51"),
        "{{date:YYYY年MM月DD日}}" => ("Custom Date Format", "2026-12-18"),
        "{{date:YYYY/MM}}" => ("Year & Month", "2026/12"),
        "{{clipboard}}" => ("Clipboard Text", "<Clipboard Text>"),
        "{{clipboard_trim}}" => ("Trimmed Clipboard", "<Trimmed Text>"),
        "{{upper:clipboard}}" => ("Uppercase Clipboard", "<UPPERCASE>"),
        "{{lower:clipboard}}" => ("Lowercase Clipboard", "<lowercase>"),
        "{{cursor}}" => ("Cursor Position", "|"),
        "{{uuid}}" => ("Random UUID v4", "550e8400-e29b-41d4-a716-446655440000"),
        "{{timestamp}}" => ("Unix Timestamp", "1797184943"),
        "{{user}}" => ("Windows Username", "User"),
        _ => ("Dynamic Macro", ""),
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// 5. Picasa 看图器 41 种 100% 真实支持格式 (对齐 src/viewer/src/constants.rs)
// ═════════════════════════════════════════════════════════════════════════════

pub const REAL_PICASA_FORMAT_GROUPS: &[(&str, &[&str])] = &[
    (
        "常规位图 (16)",
        &[
            "jpg", "jpeg", "jpe", "jfif", "pjpeg", "png", "apng", "webp",
            "gif", "bmp", "dib", "rle", "ico", "cur", "tif", "tiff",
        ],
    ),
    (
        "现代高清与矢量 (9)",
        &["svg", "svgz", "avif", "heic", "heif", "hif", "wdp", "hdp", "jxr"],
    ),
    (
        "图形与游戏纹理 (6)",
        &["tga", "qoi", "ppm", "pgm", "pbm", "dds"],
    ),
    (
        "专业相机 RAW (10)",
        &["dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "pef", "raf", "srw"],
    ),
];

/// 返回 Picasa 看图器格式分组对应的英文标题
pub fn picasa_format_group_en(title_zh: &str) -> &'static str {
    match title_zh {
        "常规位图 (16)" => "Standard Raster (16)",
        "现代高清与矢量 (9)" => "Modern HDR & Vector (9)",
        "图形与游戏纹理 (6)" => "Graphics & Game Textures (6)",
        "专业相机 RAW (10)" => "Camera RAW (10)",
        _ => "Image Formats",
    }
}

/// 按全局规则对给定热键列表按 7 域分组并按高频优先级排序
pub fn group_hotkey_names<'a, T>(
    items: &'a [T],
    name_fn: impl Fn(&T) -> &str,
) -> Vec<(HotkeyDomainSpec, Vec<&'a T>)> {
    let mut buckets: HashMap<HotkeyDomainId, Vec<(u16, String, &'a T)>> = HashMap::new();
    for item in items {
        let name = name_fn(item);
        let (dom, rank) = classify_hotkey_domain_and_rank(name);
        buckets.entry(dom).or_default().push((rank, name.to_string(), item));
    }
    let mut out = Vec::new();
    for spec in HOTKEY_DOMAIN_SPECS {
        if let Some(mut list) = buckets.remove(&spec.id) {
            list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            out.push((*spec, list.into_iter().map(|(_, _, it)| it).collect()));
        }
    }
    out
}

// ═════════════════════════════════════════════════════════════════════════════
// 6. 鼠标摇杆手势场景预设与单键位推荐高频动作 (SSOT)
// ═════════════════════════════════════════════════════════════════════════════

/// 全部受支持的规范摇杆手势编码（右左 / 左右 / 右中 / 左中）
pub const ROCKER_GESTURE_CODES: &[&str] = &[
    "RButton+LClick",
    "LButton+RClick",
    "RButton+MClick",
    "LButton+MClick",
];

/// 判断手势编码是否为合法的标准双键摇杆编码
pub fn is_valid_rocker_gesture_code(code: &str) -> bool {
    let trimmed = code.trim();
    ROCKER_GESTURE_CODES
        .iter()
        .any(|c| c.eq_ignore_ascii_case(trimmed))
}

/// 摇杆预设/推荐动作模板（纯净零 UI 耦合，精确对齐 GestureAction type 0/2）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RockerActionTemplate {
    /// 模拟快捷键（type = 0, keyStroke）
    SendKeys(&'static str),
    /// 内置命令（type = 2, builtinCmd — 精确对应 BUILTIN_COMMANDS 非废弃索引）
    BuiltinCommand(usize),
}

/// 摇杆场景预设中的单条规则模板
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RockerPresetRule {
    pub gesture_code: &'static str,
    pub enabled: bool,
    pub name_i18n_key: &'static str,
    pub name_zh: &'static str,
    pub name_en: &'static str,
    pub desc_i18n_key: &'static str,
    pub desc_zh: &'static str,
    pub desc_en: &'static str,
    pub action: RockerActionTemplate,
}

/// 摇杆经典场景一键预设
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RockerScenarioPreset {
    pub id: &'static str,
    pub title_i18n_key: &'static str,
    pub title_zh: &'static str,
    pub title_en: &'static str,
    pub summary_i18n_key: &'static str,
    pub summary_zh: &'static str,
    pub summary_en: &'static str,
    pub icon: &'static str,
    pub rules: &'static [RockerPresetRule],
}

const ROCKER_RULES_NAVIGATION: &[RockerPresetRule] = &[
    RockerPresetRule {
        gesture_code: "RButton+LClick",
        enabled: true,
        name_i18n_key: "gesture.rocker.actionBack",
        name_zh: "后退",
        name_en: "Back",
        desc_i18n_key: "gesture.rocker.actionBackDesc",
        desc_zh: "返回上一页（Opera / Vivaldi 经典摇杆）",
        desc_en: "Go back to previous page (classic Opera / Vivaldi rocker)",
        action: RockerActionTemplate::SendKeys("Alt+Left"),
    },
    RockerPresetRule {
        gesture_code: "LButton+RClick",
        enabled: true,
        name_i18n_key: "gesture.rocker.actionForward",
        name_zh: "前进",
        name_en: "Forward",
        desc_i18n_key: "gesture.rocker.actionForwardDesc",
        desc_zh: "前进至下一页",
        desc_en: "Go forward to next page",
        action: RockerActionTemplate::SendKeys("Alt+Right"),
    },
    RockerPresetRule {
        gesture_code: "RButton+MClick",
        enabled: true,
        name_i18n_key: "gesture.rocker.actionCloseTab",
        name_zh: "关闭标签页",
        name_en: "Close Tab",
        desc_i18n_key: "gesture.rocker.actionCloseTabDesc",
        desc_zh: "关闭当前标签页",
        desc_en: "Close current tab",
        action: RockerActionTemplate::SendKeys("Ctrl+W"),
    },
];

const ROCKER_RULES_TABS: &[RockerPresetRule] = &[
    RockerPresetRule {
        gesture_code: "RButton+LClick",
        enabled: true,
        name_i18n_key: "gesture.rocker.actionPrevTab",
        name_zh: "上一个标签页",
        name_en: "Previous Tab",
        desc_i18n_key: "gesture.rocker.actionPrevTabDesc",
        desc_zh: "切换到左侧相邻标签页（与右键滚轮零冲突）",
        desc_en: "Switch to previous tab (zero conflict with right-wheel)",
        action: RockerActionTemplate::SendKeys("Ctrl+Shift+Tab"),
    },
    RockerPresetRule {
        gesture_code: "LButton+RClick",
        enabled: true,
        name_i18n_key: "gesture.rocker.actionNextTab",
        name_zh: "下一个标签页",
        name_en: "Next Tab",
        desc_i18n_key: "gesture.rocker.actionNextTabDesc",
        desc_zh: "切换到右侧相邻标签页",
        desc_en: "Switch to next tab",
        action: RockerActionTemplate::SendKeys("Ctrl+Tab"),
    },
    RockerPresetRule {
        gesture_code: "RButton+MClick",
        enabled: true,
        name_i18n_key: "gesture.rocker.actionReopenTab",
        name_zh: "恢复关闭的标签页",
        name_en: "Reopen Closed Tab",
        desc_i18n_key: "gesture.rocker.actionReopenTabDesc",
        desc_zh: "重新打开刚关闭的标签页",
        desc_en: "Reopen the most recently closed tab",
        action: RockerActionTemplate::SendKeys("Ctrl+Shift+T"),
    },
];

const ROCKER_RULES_EDITING: &[RockerPresetRule] = &[
    RockerPresetRule {
        gesture_code: "RButton+LClick",
        enabled: true,
        name_i18n_key: "gesture.rocker.actionUndo",
        name_zh: "撤销",
        name_en: "Undo",
        desc_i18n_key: "gesture.rocker.actionUndoDesc",
        desc_zh: "单手快速撤销上一步操作",
        desc_en: "Quickly undo the last action with one hand",
        action: RockerActionTemplate::SendKeys("Ctrl+Z"),
    },
    RockerPresetRule {
        gesture_code: "LButton+RClick",
        enabled: true,
        name_i18n_key: "gesture.rocker.actionRedo",
        name_zh: "重做",
        name_en: "Redo",
        desc_i18n_key: "gesture.rocker.actionRedoDesc",
        desc_zh: "单手重做已撤销的操作",
        desc_en: "Redo the previously undone action",
        action: RockerActionTemplate::SendKeys("Ctrl+Y"),
    },
    RockerPresetRule {
        gesture_code: "RButton+MClick",
        enabled: true,
        name_i18n_key: "gesture.rocker.actionPaste",
        name_zh: "粘贴",
        name_en: "Paste",
        desc_i18n_key: "gesture.rocker.actionPasteDesc",
        desc_zh: "直接粘贴剪贴板内容",
        desc_en: "Paste clipboard content directly",
        action: RockerActionTemplate::SendKeys("Ctrl+V"),
    },
];

const ROCKER_RULES_RIGHT_ONLY: &[RockerPresetRule] = &[
    RockerPresetRule {
        gesture_code: "RButton+LClick",
        enabled: true,
        name_i18n_key: "gesture.rocker.actionCloseTab",
        name_zh: "关闭标签页",
        name_en: "Close Tab",
        desc_i18n_key: "gesture.rocker.actionCloseTabDesc",
        desc_zh: "关闭当前标签页",
        desc_en: "Close current tab",
        action: RockerActionTemplate::SendKeys("Ctrl+W"),
    },
    RockerPresetRule {
        gesture_code: "RButton+MClick",
        enabled: true,
        name_i18n_key: "gesture.rocker.actionInstantSearch",
        name_zh: "呼出全局搜索",
        name_en: "Instant Search",
        desc_i18n_key: "gesture.rocker.actionInstantSearchDesc",
        desc_zh: "随时一键呼出 Tools3000 全局快速搜索",
        desc_en: "Open Tools3000 Instant Search anytime",
        action: RockerActionTemplate::BuiltinCommand(16),
    },
    RockerPresetRule {
        gesture_code: "LButton+RClick",
        enabled: false,
        name_i18n_key: "gesture.rocker.actionForward",
        name_zh: "前进",
        name_en: "Forward",
        desc_i18n_key: "gesture.rocker.actionLeftDisabledDesc",
        desc_zh: "已停用左摇杆，彻底避免拖拽、游戏或设计误触",
        desc_en: "Left rocker disabled to avoid accidental drag, gaming, or design triggers",
        action: RockerActionTemplate::SendKeys("Alt+Right"),
    },
    RockerPresetRule {
        gesture_code: "LButton+MClick",
        enabled: false,
        name_i18n_key: "gesture.rocker.actionReopenTab",
        name_zh: "恢复关闭的标签页",
        name_en: "Reopen Closed Tab",
        desc_i18n_key: "gesture.rocker.actionLeftDisabledDesc",
        desc_zh: "已停用左摇杆，彻底避免拖拽、游戏或设计误触",
        desc_en: "Left rocker disabled to avoid accidental drag, gaming, or design triggers",
        action: RockerActionTemplate::SendKeys("Ctrl+Shift+T"),
    },
];

/// 4 套经典鼠标摇杆场景一键预设（纯净数据层单一事实源）
pub const ROCKER_SCENARIO_PRESETS: &[RockerScenarioPreset] = &[
    RockerScenarioPreset {
        id: "navigation",
        title_i18n_key: "gesture.rocker.presetNavigationTitle",
        title_zh: "经典导航流",
        title_en: "Classic Navigation",
        summary_i18n_key: "gesture.rocker.presetNavigationSummary",
        summary_zh: "右键+左点 后退 · 左键+右点 前进 · 右键+中点 关标签",
        summary_en: "R+L Back · L+R Forward · R+M Close Tab",
        icon: "navigation",
        rules: ROCKER_RULES_NAVIGATION,
    },
    RockerScenarioPreset {
        id: "tabs",
        title_i18n_key: "gesture.rocker.presetTabsTitle",
        title_zh: "多标签切换流",
        title_en: "Multi-Tab Flow",
        summary_i18n_key: "gesture.rocker.presetTabsSummary",
        summary_zh: "右键+左点 上一标签 · 左键+右点 下一标签 · 右键+中点 恢复标签",
        summary_en: "R+L Prev Tab · L+R Next Tab · R+M Reopen Tab",
        icon: "layers",
        rules: ROCKER_RULES_TABS,
    },
    RockerScenarioPreset {
        id: "editing",
        title_i18n_key: "gesture.rocker.presetEditingTitle",
        title_zh: "单手办公编辑流",
        title_en: "One-Hand Editing",
        summary_i18n_key: "gesture.rocker.presetEditingSummary",
        summary_zh: "右键+左点 撤销 · 左键+右点 重做 · 右键+中点 粘贴",
        summary_en: "R+L Undo · L+R Redo · R+M Paste",
        icon: "pencil",
        rules: ROCKER_RULES_EDITING,
    },
    RockerScenarioPreset {
        id: "right_only",
        title_i18n_key: "gesture.rocker.presetRightOnlyTitle",
        title_zh: "零误触单边流",
        title_en: "Right-Only Safe",
        summary_i18n_key: "gesture.rocker.presetRightOnlySummary",
        summary_zh: "右键+左点 关标签 · 右键+中点 全局搜索 · 关闭左摇杆",
        summary_en: "R+L Close Tab · R+M Instant Search · Left Rocker Off",
        icon: "shield-check",
        rules: ROCKER_RULES_RIGHT_ONLY,
    },
];

/// 单摇杆键位的推荐高频动作条目（用于新建/编辑手势弹窗一键快填）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RockerQuickActionSpec {
    pub id: &'static str,
    pub label_i18n_key: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub desc_i18n_key: &'static str,
    pub desc_zh: &'static str,
    pub desc_en: &'static str,
    pub action: RockerActionTemplate,
}

/// 按摇杆手势编码分组的推荐高频动作集合
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RockerQuickActionGroup {
    pub gesture_code: &'static str,
    pub actions: &'static [RockerQuickActionSpec],
}

const ROCKER_QUICK_RL: &[RockerQuickActionSpec] = &[
    RockerQuickActionSpec {
        id: "rl_back",
        label_i18n_key: "gesture.rocker.actionBack",
        label_zh: "后退",
        label_en: "Back",
        desc_i18n_key: "gesture.rocker.actionBackDesc",
        desc_zh: "返回上一页（Opera / Vivaldi 经典摇杆）",
        desc_en: "Go back to previous page (classic Opera / Vivaldi rocker)",
        action: RockerActionTemplate::SendKeys("Alt+Left"),
    },
    RockerQuickActionSpec {
        id: "rl_prev_tab",
        label_i18n_key: "gesture.rocker.actionPrevTab",
        label_zh: "上一个标签页",
        label_en: "Previous Tab",
        desc_i18n_key: "gesture.rocker.actionPrevTabDesc",
        desc_zh: "切换到左侧相邻标签页（与右键滚轮零冲突）",
        desc_en: "Switch to previous tab (zero conflict with right-wheel)",
        action: RockerActionTemplate::SendKeys("Ctrl+Shift+Tab"),
    },
    RockerQuickActionSpec {
        id: "rl_undo",
        label_i18n_key: "gesture.rocker.actionUndo",
        label_zh: "撤销",
        label_en: "Undo",
        desc_i18n_key: "gesture.rocker.actionUndoDesc",
        desc_zh: "单手快速撤销上一步操作",
        desc_en: "Quickly undo the last action with one hand",
        action: RockerActionTemplate::SendKeys("Ctrl+Z"),
    },
    RockerQuickActionSpec {
        id: "rl_close_tab",
        label_i18n_key: "gesture.rocker.actionCloseTab",
        label_zh: "关闭标签页",
        label_en: "Close Tab",
        desc_i18n_key: "gesture.rocker.actionCloseTabDesc",
        desc_zh: "关闭当前标签页",
        desc_en: "Close current tab",
        action: RockerActionTemplate::SendKeys("Ctrl+W"),
    },
    RockerQuickActionSpec {
        id: "rl_paste",
        label_i18n_key: "gesture.rocker.actionPaste",
        label_zh: "粘贴",
        label_en: "Paste",
        desc_i18n_key: "gesture.rocker.actionPasteDesc",
        desc_zh: "直接粘贴剪贴板内容",
        desc_en: "Paste clipboard content directly",
        action: RockerActionTemplate::SendKeys("Ctrl+V"),
    },
];

const ROCKER_QUICK_LR: &[RockerQuickActionSpec] = &[
    RockerQuickActionSpec {
        id: "lr_forward",
        label_i18n_key: "gesture.rocker.actionForward",
        label_zh: "前进",
        label_en: "Forward",
        desc_i18n_key: "gesture.rocker.actionForwardDesc",
        desc_zh: "前进至下一页",
        desc_en: "Go forward to next page",
        action: RockerActionTemplate::SendKeys("Alt+Right"),
    },
    RockerQuickActionSpec {
        id: "lr_next_tab",
        label_i18n_key: "gesture.rocker.actionNextTab",
        label_zh: "下一个标签页",
        label_en: "Next Tab",
        desc_i18n_key: "gesture.rocker.actionNextTabDesc",
        desc_zh: "切换到右侧相邻标签页",
        desc_en: "Switch to next tab",
        action: RockerActionTemplate::SendKeys("Ctrl+Tab"),
    },
    RockerQuickActionSpec {
        id: "lr_redo",
        label_i18n_key: "gesture.rocker.actionRedo",
        label_zh: "重做",
        label_en: "Redo",
        desc_i18n_key: "gesture.rocker.actionRedoDesc",
        desc_zh: "单手重做已撤销的操作",
        desc_en: "Redo the previously undone action",
        action: RockerActionTemplate::SendKeys("Ctrl+Y"),
    },
    RockerQuickActionSpec {
        id: "lr_new_tab",
        label_i18n_key: "gesture.rocker.actionNewTab",
        label_zh: "新建标签页",
        label_en: "New Tab",
        desc_i18n_key: "gesture.rocker.actionNewTabDesc",
        desc_zh: "新建一个空白标签页",
        desc_en: "Open a new blank tab",
        action: RockerActionTemplate::SendKeys("Ctrl+T"),
    },
    RockerQuickActionSpec {
        id: "lr_copy",
        label_i18n_key: "gesture.rocker.actionCopy",
        label_zh: "复制",
        label_en: "Copy",
        desc_i18n_key: "gesture.rocker.actionCopyDesc",
        desc_zh: "复制当前选中内容",
        desc_en: "Copy current selection",
        action: RockerActionTemplate::SendKeys("Ctrl+C"),
    },
];

const ROCKER_QUICK_RM: &[RockerQuickActionSpec] = &[
    RockerQuickActionSpec {
        id: "rm_close_tab",
        label_i18n_key: "gesture.rocker.actionCloseTab",
        label_zh: "关闭标签页",
        label_en: "Close Tab",
        desc_i18n_key: "gesture.rocker.actionCloseTabDesc",
        desc_zh: "关闭当前标签页",
        desc_en: "Close current tab",
        action: RockerActionTemplate::SendKeys("Ctrl+W"),
    },
    RockerQuickActionSpec {
        id: "rm_reopen_tab",
        label_i18n_key: "gesture.rocker.actionReopenTab",
        label_zh: "恢复关闭的标签页",
        label_en: "Reopen Closed Tab",
        desc_i18n_key: "gesture.rocker.actionReopenTabDesc",
        desc_zh: "重新打开刚关闭的标签页",
        desc_en: "Reopen the most recently closed tab",
        action: RockerActionTemplate::SendKeys("Ctrl+Shift+T"),
    },
    RockerQuickActionSpec {
        id: "rm_topmost",
        label_i18n_key: "gesture.rocker.actionToggleTopmost",
        label_zh: "切换窗口置顶",
        label_en: "Toggle Always on Top",
        desc_i18n_key: "gesture.rocker.actionToggleTopmostDesc",
        desc_zh: "将当前窗口固定在最前端或取消置顶",
        desc_en: "Pin or unpin the active window on top",
        action: RockerActionTemplate::BuiltinCommand(13),
    },
    RockerQuickActionSpec {
        id: "rm_search",
        label_i18n_key: "gesture.rocker.actionInstantSearch",
        label_zh: "呼出全局搜索",
        label_en: "Instant Search",
        desc_i18n_key: "gesture.rocker.actionInstantSearchDesc",
        desc_zh: "随时一键呼出 Tools3000 全局快速搜索",
        desc_en: "Open Tools3000 Instant Search anytime",
        action: RockerActionTemplate::BuiltinCommand(16),
    },
    RockerQuickActionSpec {
        id: "rm_mute",
        label_i18n_key: "gesture.rocker.actionVolumeMute",
        label_zh: "系统静音切换",
        label_en: "Volume Mute",
        desc_i18n_key: "gesture.rocker.actionVolumeMuteDesc",
        desc_zh: "一键静音或恢复系统音量",
        desc_en: "Mute or unmute system volume",
        action: RockerActionTemplate::BuiltinCommand(24),
    },
];

const ROCKER_QUICK_LM: &[RockerQuickActionSpec] = &[
    RockerQuickActionSpec {
        id: "lm_reopen_tab",
        label_i18n_key: "gesture.rocker.actionReopenTab",
        label_zh: "恢复关闭的标签页",
        label_en: "Reopen Closed Tab",
        desc_i18n_key: "gesture.rocker.actionReopenTabDesc",
        desc_zh: "重新打开刚关闭的标签页",
        desc_en: "Reopen the most recently closed tab",
        action: RockerActionTemplate::SendKeys("Ctrl+Shift+T"),
    },
    RockerQuickActionSpec {
        id: "lm_new_tab",
        label_i18n_key: "gesture.rocker.actionNewTab",
        label_zh: "新建标签页",
        label_en: "New Tab",
        desc_i18n_key: "gesture.rocker.actionNewTabDesc",
        desc_zh: "新建一个空白标签页",
        desc_en: "Open a new blank tab",
        action: RockerActionTemplate::SendKeys("Ctrl+T"),
    },
    RockerQuickActionSpec {
        id: "lm_copy",
        label_i18n_key: "gesture.rocker.actionCopy",
        label_zh: "复制",
        label_en: "Copy",
        desc_i18n_key: "gesture.rocker.actionCopyDesc",
        desc_zh: "复制当前选中内容",
        desc_en: "Copy current selection",
        action: RockerActionTemplate::SendKeys("Ctrl+C"),
    },
    RockerQuickActionSpec {
        id: "lm_search",
        label_i18n_key: "gesture.rocker.actionInstantSearch",
        label_zh: "呼出全局搜索",
        label_en: "Instant Search",
        desc_i18n_key: "gesture.rocker.actionInstantSearchDesc",
        desc_zh: "随时一键呼出 Tools3000 全局快速搜索",
        desc_en: "Open Tools3000 Instant Search anytime",
        action: RockerActionTemplate::BuiltinCommand(16),
    },
    RockerQuickActionSpec {
        id: "lm_topmost",
        label_i18n_key: "gesture.rocker.actionToggleTopmost",
        label_zh: "切换窗口置顶",
        label_en: "Toggle Always on Top",
        desc_i18n_key: "gesture.rocker.actionToggleTopmostDesc",
        desc_zh: "将当前窗口固定在最前端或取消置顶",
        desc_en: "Pin or unpin the active window on top",
        action: RockerActionTemplate::BuiltinCommand(13),
    },
];

/// 按摇杆编码分组的单键位高频推荐动作 SSOT
pub const ROCKER_QUICK_ACTIONS: &[RockerQuickActionGroup] = &[
    RockerQuickActionGroup {
        gesture_code: "RButton+LClick",
        actions: ROCKER_QUICK_RL,
    },
    RockerQuickActionGroup {
        gesture_code: "LButton+RClick",
        actions: ROCKER_QUICK_LR,
    },
    RockerQuickActionGroup {
        gesture_code: "RButton+MClick",
        actions: ROCKER_QUICK_RM,
    },
    RockerQuickActionGroup {
        gesture_code: "LButton+MClick",
        actions: ROCKER_QUICK_LM,
    },
];

/// 根据当前手势编码（忽略大小写及前缀差异）查询对应的推荐高频动作列表；
/// 严格区分纯双键摇杆与带方向轨迹的末端修饰手势（如 L+LClick / U+MClick 绝不误命中）。
pub fn rocker_quick_actions_for(code: &str) -> &'static [RockerQuickActionSpec] {
    let upper = code.trim().to_ascii_uppercase();
    let canonical = match upper.as_str() {
        "RBUTTON+LCLICK" | "RIGHT+LCLICK" | "LCLICK" => "RButton+LClick",
        "LBUTTON+RCLICK" | "LEFT+RCLICK" | "RCLICK" => "LButton+RClick",
        "RBUTTON+MCLICK" | "RIGHT+MCLICK" | "MCLICK" => "RButton+MClick",
        "LBUTTON+MCLICK" | "LEFT+MCLICK" => "LButton+MClick",
        _ => return &[],
    };
    ROCKER_QUICK_ACTIONS
        .iter()
        .find(|g| g.gesture_code == canonical)
        .map(|g| g.actions)
        .unwrap_or(&[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picasa_formats_count_is_exact_41() {
        let total: usize = REAL_PICASA_FORMAT_GROUPS.iter().map(|(_, g)| g.len()).sum();
        assert_eq!(total, 41);
    }

    #[test]
    fn builtin_commands_cover_all_62_indices_in_order() {
        assert_eq!(BUILTIN_COMMANDS.len(), 63);
        for (i, c) in BUILTIN_COMMANDS.iter().enumerate() {
            assert_eq!(c.index, i);
        }
        assert!(filter_builtin_commands("tuopan", None).iter().any(|c| c.index == 36));
        assert!(filter_builtin_commands("yuanwei", None).iter().any(|c| c.index == 51));
        assert!(filter_builtin_commands("chaojimianban", None).iter().any(|c| c.index == 52));
        assert!(filter_builtin_commands("ocr", None).iter().any(|c| c.index == 53));
        assert!(filter_builtin_commands("yitu", None).iter().any(|c| c.index == 54));
        assert!(filter_builtin_commands("dongzuoliu", None).iter().any(|c| c.index == 55));
        assert!(filter_builtin_commands("daiban", None).iter().any(|c| c.index == 56));
        assert!(filter_builtin_commands("huatu", None).iter().any(|c| c.index == 57));
        assert!(filter_builtin_commands("jianfan", None).iter().any(|c| c.index == 58));
        assert!(filter_builtin_commands("huakuang", None).iter().any(|c| c.index == 60));
        assert!(filter_builtin_commands("wugan", None).iter().any(|c| c.index == 61));
        assert!(filter_builtin_commands("tubiao", None).iter().any(|c| c.index == 62));
        assert_eq!(resolve_hotkey_display_name("Convert Chinese Script", true), "划词简繁互转（离线原位替换）");
        assert_eq!(resolve_hotkey_display_name("Convert Chinese Script", false), "Offline Chinese Script Convert");
        assert_eq!(classify_hotkey_domain_and_rank("Convert Chinese Script").0, HotkeyDomainId::PinOcr);
        assert_eq!(resolve_hotkey_display_name("Toggle Screen Annotator", true), "屏幕实时画图 / 标注");
        assert_eq!(resolve_hotkey_display_name("Toggle Screen Annotator", false), "Toggle Screen Drawing");
        assert_eq!(classify_hotkey_domain_and_rank("Toggle Screen Annotator").0, HotkeyDomainId::Input);
        assert!(hotkey_supports_app_exclusion("Toggle Screen Annotator"));
        assert!(HOTKEY_CATALOG
            .iter()
            .find(|e| e.raw_name == "Toggle Screen Annotator")
            .is_some_and(|e| e.supports_app_exclusion));
    }

    #[test]
    fn quick_capture_hotkeys_are_registered_in_catalog() {
        assert_eq!(resolve_hotkey_display_name("Quick Fullscreen Capture", true), "静默全屏截图");
        assert_eq!(resolve_hotkey_display_name("Quick Fullscreen Capture", false), "Quick Fullscreen Capture");
        assert_eq!(resolve_hotkey_display_name("Quick Window Capture", true), "静默窗口截图");
        assert_eq!(resolve_hotkey_display_name("Quick Window Capture", false), "Quick Window Capture");
        assert_eq!(classify_hotkey_domain_and_rank("Quick Fullscreen Capture").0, HotkeyDomainId::Core);
        assert_eq!(classify_hotkey_domain_and_rank("Quick Window Capture").0, HotkeyDomainId::Core);
    }

    #[test]
    fn delayed_capture_and_pin_undo_hotkeys_registered_without_default_conflicts() {
        assert_eq!(
            resolve_hotkey_display_name("Delayed Capture", true),
            "延时截图（倒计时截右键菜单）"
        );
        assert_eq!(
            resolve_hotkey_display_name("Delayed Capture", false),
            "Delayed Capture (Countdown)"
        );
        assert_eq!(
            classify_hotkey_domain_and_rank("Delayed Capture").0,
            HotkeyDomainId::Core
        );
        assert_eq!(default_capture_hotkey("Delayed Capture"), Some(""));

        assert_eq!(
            resolve_hotkey_display_name("Pin Undo Close", true),
            "恢复最近关闭的贴图"
        );
        assert_eq!(
            resolve_hotkey_display_name("Pin Undo Close", false),
            "Restore Last Closed Pin"
        );
        assert_eq!(
            classify_hotkey_domain_and_rank("Pin Undo Close").0,
            HotkeyDomainId::PinOcr
        );
        assert_eq!(default_capture_hotkey("Pin Undo Close"), Some("Shift+F3"));

        // 校验全部非空默认截图/贴图快捷键两两无重复（尤其确认 Shift+F3 无冲突）
        let mut seen_shortcuts = std::collections::HashSet::new();
        for &(name, shortcut) in CAPTURE_DEFAULT_HOTKEYS {
            assert!(
                HOTKEY_CATALOG.iter().any(|e| e.raw_name == name),
                "default hotkey '{name}' missing from HOTKEY_CATALOG"
            );
            let norm = shortcut.trim().to_ascii_lowercase();
            if !norm.is_empty() {
                assert!(
                    seen_shortcuts.insert(norm.clone()),
                    "duplicate default capture/pin shortcut '{shortcut}' on '{name}'"
                );
            }
        }
    }

    #[test]
    fn open_translator_hotkey_is_registered_in_pin_ocr_domain_without_conflicts() {
        assert_eq!(resolve_hotkey_display_name("Open Translator", true), "打开独立翻译窗口");
        assert_eq!(resolve_hotkey_display_name("Open Translator", false), "Open Translator Window");
        assert_eq!(classify_hotkey_domain_and_rank("Open Translator").0, HotkeyDomainId::PinOcr);
        assert_eq!(default_capture_hotkey("Open Translator"), Some("Alt+Shift+T"));
        assert_eq!(default_capture_hotkey("Record"), Some("Alt+Shift+R"));
        assert_eq!(default_capture_hotkey("OCR"), Some("Alt+Shift+O"));
    }

    #[test]
    fn real_text_expander_macros_have_zero_fake_tokens() {
        assert_eq!(REAL_TEXT_EXPANDER_MACROS.len(), 30);
        let mut seen = std::collections::HashSet::new();
        for m in REAL_TEXT_EXPANDER_MACROS {
            assert!(
                seen.insert(m.token),
                "duplicate macro token {} in REAL_TEXT_EXPANDER_MACROS",
                m.token
            );
            assert!(
                TEXT_EXPANDER_MACRO_GROUPS.contains(&m.group),
                "macro {} belongs to unlisted group {}",
                m.token,
                m.group
            );
            assert_ne!(
                text_expander_macro_en(m.token).0,
                "Dynamic Macro",
                "missing English label mapping for macro {}",
                m.token
            );
        }
        for required in [
            "{{year}}",
            "{{year2}}",
            "{{month}}",
            "{{month_num}}",
            "{{day}}",
            "{{day_num}}",
            "{{hour}}",
            "{{minute}}",
            "{{second}}",
            "{{quarter}}",
            "{{week}}",
            "{{date:YYYY年MM月DD日}}",
            "{{date:YYYY/MM}}",
            "{{upper:clipboard}}",
            "{{lower:clipboard}}",
        ] {
            assert!(
                REAL_TEXT_EXPANDER_MACROS.iter().any(|m| m.token == required),
                "expected real macro {required} to be registered"
            );
        }
        for fake in ["{{iso_date}}", "{{host}}", "{{random4}}"] {
            assert!(
                !REAL_TEXT_EXPANDER_MACROS.iter().any(|m| m.token == fake),
                "fake macro {fake} must not exist"
            );
        }
    }

    #[test]
    fn rocker_scenario_presets_and_quick_actions_are_valid_and_unique() {
        // 1. 核验核心摇杆常用内置命令索引全部在范围内且非废弃
        for &idx in &[1usize, 12, 13, 16, 24, 31, 37, 52] {
            let cmd = BUILTIN_COMMANDS
                .get(idx)
                .unwrap_or_else(|| panic!("builtin cmd #{idx} out of range"));
            assert!(!cmd.deprecated, "builtin cmd #{idx} must not be deprecated");
        }

        // 2. 校验 4 套经典摇杆场景预设：ID 唯一、gesture_code 合法且同方案不重复、动作模板全部有效
        assert_eq!(ROCKER_SCENARIO_PRESETS.len(), 4);
        let mut preset_ids = std::collections::HashSet::new();
        for preset in ROCKER_SCENARIO_PRESETS {
            assert!(!preset.id.is_empty());
            assert!(
                preset_ids.insert(preset.id),
                "duplicate rocker scenario preset id: {}",
                preset.id
            );
            assert!(!preset.rules.is_empty());
            let mut rule_codes = std::collections::HashSet::new();
            for rule in preset.rules {
                assert!(
                    is_valid_rocker_gesture_code(rule.gesture_code),
                    "invalid rocker gesture_code '{}' in preset '{}'",
                    rule.gesture_code,
                    preset.id
                );
                assert!(
                    rule_codes.insert(rule.gesture_code.to_ascii_uppercase()),
                    "duplicate gesture_code '{}' inside preset '{}'",
                    rule.gesture_code,
                    preset.id
                );
                match rule.action {
                    RockerActionTemplate::SendKeys(ks) => {
                        assert!(!ks.trim().is_empty(), "empty SendKeys in preset '{}'", preset.id);
                    }
                    RockerActionTemplate::BuiltinCommand(idx) => {
                        let cmd = BUILTIN_COMMANDS.get(idx).unwrap_or_else(|| {
                            panic!("builtin cmd #{idx} out of range in preset '{}'", preset.id)
                        });
                        assert!(
                            !cmd.deprecated,
                            "deprecated builtin cmd #{idx} in preset '{}'",
                            preset.id
                        );
                    }
                }
            }
        }

        // 3. 校验 4 组单键位高频推荐动作：分组代码唯一、动作 ID 全局唯一、动作模板合法
        assert_eq!(ROCKER_QUICK_ACTIONS.len(), 4);
        let mut group_codes = std::collections::HashSet::new();
        let mut quick_ids = std::collections::HashSet::new();
        for group in ROCKER_QUICK_ACTIONS {
            assert!(
                is_valid_rocker_gesture_code(group.gesture_code),
                "invalid rocker quick action group code '{}'",
                group.gesture_code
            );
            assert!(
                group_codes.insert(group.gesture_code.to_ascii_uppercase()),
                "duplicate rocker quick action group '{}'",
                group.gesture_code
            );
            assert_eq!(group.actions.len(), 5);
            for item in group.actions {
                assert!(
                    quick_ids.insert(item.id),
                    "duplicate rocker quick action id '{}'",
                    item.id
                );
                match item.action {
                    RockerActionTemplate::SendKeys(ks) => assert!(!ks.trim().is_empty()),
                    RockerActionTemplate::BuiltinCommand(idx) => {
                        let cmd = BUILTIN_COMMANDS
                            .get(idx)
                            .unwrap_or_else(|| panic!("builtin cmd #{idx} out of range"));
                        assert!(!cmd.deprecated, "deprecated builtin cmd #{idx}");
                    }
                }
            }
        }

        assert_eq!(rocker_quick_actions_for("RButton+LClick").len(), 5);
        assert_eq!(rocker_quick_actions_for("lbutton+rclick").len(), 5);
        assert_eq!(rocker_quick_actions_for("RButton+MClick").len(), 5);
        assert_eq!(rocker_quick_actions_for("LButton+MClick").len(), 5);
        assert!(rocker_quick_actions_for("L+LClick").is_empty());
        assert!(rocker_quick_actions_for("U+MClick").is_empty());
        assert!(rocker_quick_actions_for("D-R").is_empty());

        // 4. 校验全部摇杆预设与推荐动作声明的 i18n key 在全 16 语种词典均非空存在
        const ALL_LOCALES: &[&str] = &[
            "zh", "zh-TW", "en", "ja", "ko", "de", "fr", "es", "pt-BR", "ru", "it", "pl", "tr",
            "vi", "id", "ar",
        ];
        for preset in ROCKER_SCENARIO_PRESETS {
            for &loc in ALL_LOCALES {
                assert!(
                    !crate::i18n::lookup_builtin(loc, preset.title_i18n_key).is_empty(),
                    "missing i18n '{}' for locale '{}'",
                    preset.title_i18n_key,
                    loc
                );
                assert!(
                    !crate::i18n::lookup_builtin(loc, preset.summary_i18n_key).is_empty(),
                    "missing i18n '{}' for locale '{}'",
                    preset.summary_i18n_key,
                    loc
                );
                for rule in preset.rules {
                    assert!(
                        !crate::i18n::lookup_builtin(loc, rule.name_i18n_key).is_empty(),
                        "missing i18n '{}' for locale '{}'",
                        rule.name_i18n_key,
                        loc
                    );
                    assert!(
                        !crate::i18n::lookup_builtin(loc, rule.desc_i18n_key).is_empty(),
                        "missing i18n '{}' for locale '{}'",
                        rule.desc_i18n_key,
                        loc
                    );
                }
            }
        }
        for group in ROCKER_QUICK_ACTIONS {
            for item in group.actions {
                for &loc in ALL_LOCALES {
                    assert!(
                        !crate::i18n::lookup_builtin(loc, item.label_i18n_key).is_empty(),
                        "missing i18n '{}' for locale '{}'",
                        item.label_i18n_key,
                        loc
                    );
                    assert!(
                        !crate::i18n::lookup_builtin(loc, item.desc_i18n_key).is_empty(),
                        "missing i18n '{}' for locale '{}'",
                        item.desc_i18n_key,
                        loc
                    );
                }
            }
        }
    }
}
