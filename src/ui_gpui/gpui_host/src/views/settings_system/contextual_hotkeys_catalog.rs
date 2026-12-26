// ─────────────────────────────────────────────────────────────────────────────
// settings_system/contextual_hotkeys_catalog.rs — 7 大场景高频功能内快捷键 SSOT 目录
//
// 架构职责（GitHub Issue #511 决策 2A & 4A 单一事实源）：
//   1. 严格收录经全仓源码实证的 7 大核心场景高频功能内快捷键（严禁编造不存在键位）：
//      - 截图与标注 (CaptureBindings.cpp / CaptureShortcutPolicy.h / CaptureInputKeyboard.cpp)
//      - 桌面贴图   (PinWindowInput.cpp / PinInputController.cpp / PinWindowZoom.cpp)
//      - 全局搜索   (views/search/actions.rs)
//      - 历史剪贴板 (clipboard_ui/src/ui_runtime.rs / win32_host.rs / clipboard.slint)
//      - 待办清单   (views/todo/mod.rs / quick_add.rs / detail_pane.rs)
//      - Picasa 看图器 (viewer/src/app.rs / print.rs)
//      - QuickLook 预览 (views/quicklook/mod.rs / native_media_host.rs)
//   2. 显式区分两类条目：
//      - EditableHotkey / EditableChoice：挂载真实 setting_id，原地录制/选片并与设置页实时同步；
//      - BuiltinReadOnly：只读速查展示（含精致矢量「内置」胶囊），绝不误删、不膨胀配置文件；
//   3. 统一维护「全局热键 -> 所属功能设置页 (page, sub_tab)」映射表，支撑零迷失一键直达。
// ─────────────────────────────────────────────────────────────────────────────

use tools3000_settings_model::{classify_hotkey_domain_and_rank, HotkeyDomainId};

use super::i18n;

/// 功能内快捷键 7 大业务场景枚举（顺序即手风琴展示顺序）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ContextualSceneId {
    Capture,
    Pin,
    Search,
    Clipboard,
    Todo,
    PicasaViewer,
    QuickLook,
}

impl ContextualSceneId {
    pub(super) const fn key(self) -> &'static str {
        match self {
            Self::Capture => "capture",
            Self::Pin => "pin",
            Self::Search => "search",
            Self::Clipboard => "clipboard",
            Self::Todo => "todo",
            Self::PicasaViewer => "picasa_viewer",
            Self::QuickLook => "quicklook",
        }
    }

    /// 手风琴默认展开策略：仅默认展开高频核心第一组「截图与标注」，一屏尽览 7 大场景不刷屏
    pub(super) const fn default_expanded(self) -> bool {
        matches!(self, Self::Capture)
    }
}

/// 单个场景分组元数据（全量图标均经 `assets_icons.rs` 内置验证，0 Emoji；作用域与目标设置页 SSOT）
#[derive(Debug, Clone, Copy)]
pub(super) struct ContextualSceneSpec {
    pub id: ContextualSceneId,
    pub icon: &'static str,
    pub title_zh: &'static str,
    pub subtitle_zh: &'static str,
    pub scope_zh: &'static str,
    pub target_page: &'static str,
    pub target_sub_tab: Option<&'static str>,
}

pub(super) const CONTEXTUAL_SCENES: &[ContextualSceneSpec] = &[
    ContextualSceneSpec {
        id: ContextualSceneId::Capture,
        icon: "camera",
        title_zh: "截图与标注",
        subtitle_zh: "框选冻结桌面、选区微调、标注工具与长截图动作",
        scope_zh: "仅截图选区",
        target_page: "capture",
        target_sub_tab: Some("screenshot"),
    },
    ContextualSceneSpec {
        id: ContextualSceneId::Pin,
        icon: "pin",
        title_zh: "桌面贴图",
        subtitle_zh: "贴图缩放、透明度微调、旋转翻转、实景识字与折叠穿透",
        scope_zh: "仅贴图窗口",
        target_page: "capture",
        target_sub_tab: Some("pin_region"),
    },
    ContextualSceneSpec {
        id: ContextualSceneId::Search,
        icon: "search",
        title_zh: "全局搜索",
        subtitle_zh: "结果直开、目录定位、分类切换、快速预览与文件操作",
        scope_zh: "仅全局搜索",
        target_page: "search",
        target_sub_tab: Some("general"),
    },
    ContextualSceneSpec {
        id: ContextualSceneId::Clipboard,
        icon: "clipboard-list",
        title_zh: "历史剪贴板",
        subtitle_zh: "极速粘贴、序号直贴、备注编辑、置顶排序与分组切换",
        scope_zh: "仅剪贴板",
        target_page: "clipboard",
        target_sub_tab: Some("behavior"),
    },
    ContextualSceneSpec {
        id: ContextualSceneId::Todo,
        icon: "square-check",
        title_zh: "待办清单 To Do",
        subtitle_zh: "极速录入、画中画置顶微窗、剪贴板附件与清单操作",
        scope_zh: "仅待办清单",
        target_page: "todo",
        target_sub_tab: None,
    },
    ContextualSceneSpec {
        id: ContextualSceneId::PicasaViewer,
        icon: "image",
        title_zh: "Picasa 看图器",
        subtitle_zh: "切图缩放、原始像素、旋转翻转、动图播控与一键贴图",
        scope_zh: "仅看图器",
        target_page: "picasa_viewer",
        target_sub_tab: None,
    },
    ContextualSceneSpec {
        id: ContextualSceneId::QuickLook,
        icon: "eye",
        title_zh: "QuickLook 预览",
        subtitle_zh: "空格收放、同目录翻页、页内查找、图片与代码视图切换",
        scope_zh: "仅空格预览",
        target_page: "plugins",
        target_sub_tab: None,
    },
];

pub(super) fn find_contextual_scene(id: ContextualSceneId) -> &'static ContextualSceneSpec {
    CONTEXTUAL_SCENES
        .iter()
        .find(|s| s.id == id)
        .unwrap_or(&CONTEXTUAL_SCENES[0])
}

/// 功能内快捷键绑定类型（严格隔离可写设置项与内置只读速查项）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ContextualBindingKind {
    /// 可自定义快捷键录制槽（挂载真实 `settings_model` setting_id）
    EditableHotkey {
        setting_id: &'static str,
        allow_single_key: bool,
    },
    /// 可自定义离散选项芯片（如 `cap-reg-key` 历史选区轮换键 5 合法值）
    EditableChoice { setting_id: &'static str },
    /// 内置只读速查（仅展示 3D 键帽与「内置」胶囊，不写配置、不可删除）
    BuiltinReadOnly { key_combos: &'static [&'static str] },
}

/// 单条功能内快捷键 SSOT 元数据（默认继承所属场景的作用域与目标设置页，支持精准子页签覆写）
#[derive(Debug, Clone, Copy)]
pub(super) struct ContextualHotkeyEntry {
    pub id: &'static str,
    pub scene: ContextualSceneId,
    pub title_zh: &'static str,
    pub desc_zh: &'static str,
    /// 纯 ASCII 英文/拼音/同义词检索索引（辅助跨语言搜索穿透）
    pub keywords: &'static str,
    pub kind: ContextualBindingKind,
    pub target_override: Option<(&'static str, Option<&'static str>)>,
}

impl ContextualHotkeyEntry {
    pub(super) const fn is_editable(&self) -> bool {
        !matches!(self.kind, ContextualBindingKind::BuiltinReadOnly { .. })
    }

    pub(super) fn scope_zh(&self) -> &'static str {
        find_contextual_scene(self.scene).scope_zh
    }

    pub(super) fn resolve_target_page(&self) -> (&'static str, Option<&'static str>) {
        if let Some(ov) = self.target_override {
            ov
        } else {
            let scene = find_contextual_scene(self.scene);
            (scene.target_page, scene.target_sub_tab)
        }
    }
}

/// 全仓 7 大场景高频功能内快捷键唯一事实源目录（7 条可自定义 + 63 条内置速查 = 70 条）
pub(super) const CONTEXTUAL_HOTKEY_CATALOG: &[ContextualHotkeyEntry] = &[
    // ═════════════════════════════════════════════════════════════════════════
    // 1. 截图与标注 (6 条可自定义 + 11 条内置速查 = 17 条)
    // ═════════════════════════════════════════════════════════════════════════
    ContextualHotkeyEntry {
        id: "cap-sc-pin",
        scene: ContextualSceneId::Capture,
        title_zh: "截图选区内 · 贴图置顶",
        desc_zh: "在拉起截图框选状态中直接将选区生成桌面置顶贴图",
        keywords: "capture screenshot pin tietu zhiding ctrl+t",
        kind: ContextualBindingKind::EditableHotkey { setting_id: "cap-sc-pin", allow_single_key: true },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-sc-ocr",
        scene: ContextualSceneId::Capture,
        title_zh: "截图选区内 · 离线 OCR 识字",
        desc_zh: "在截图选区中一键拉起离线文本识别并复制结果",
        keywords: "capture screenshot ocr text extract shizi ctrl+o",
        kind: ContextualBindingKind::EditableHotkey { setting_id: "cap-sc-ocr", allow_single_key: true },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-sc-translate",
        scene: ContextualSceneId::Capture,
        title_zh: "截图选区内 · 划区翻译",
        desc_zh: "在截图选区中对选中文字实时进行双语对照翻译",
        keywords: "capture screenshot translate fanyi ctrl+shift+t",
        kind: ContextualBindingKind::EditableHotkey { setting_id: "cap-sc-translate", allow_single_key: true },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-sc-qrcode",
        scene: ContextualSceneId::Capture,
        title_zh: "截图选区内 · 二维码识别",
        desc_zh: "直接解码截图选区内的二维码 / 条码内容",
        keywords: "capture screenshot qrcode barcode erweima ctrl+q",
        kind: ContextualBindingKind::EditableHotkey { setting_id: "cap-sc-qrcode", allow_single_key: true },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-sc-scroll",
        scene: ContextualSceneId::Capture,
        title_zh: "截图选区内 · 滚动长截图",
        desc_zh: "在截图选区中直接切入自动滚动长图拼接模式",
        keywords: "capture screenshot scroll long changjietu ctrl+l",
        kind: ContextualBindingKind::EditableHotkey { setting_id: "cap-sc-scroll", allow_single_key: true },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-reg-key",
        scene: ContextualSceneId::Capture,
        title_zh: "截图选区内 · 历史选区轮换键",
        desc_zh: "在拉起截图遮罩时按此键快速循环切换历史保存的选区范围",
        keywords: "capture region history cycle xuanqu lunhuan r f2 f4",
        kind: ContextualBindingKind::EditableChoice { setting_id: "cap-reg-key" },
        target_override: Some(("capture", Some("pin_region"))),
    },
    ContextualHotkeyEntry {
        id: "cap-builtin-copy",
        scene: ContextualSceneId::Capture,
        title_zh: "复制选区并退出",
        desc_zh: "完成当前选区或智能探测窗口截图并复制到剪贴板",
        keywords: "capture copy clipboard finish fuzhi ctrl+c",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+C"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-builtin-enter",
        scene: ContextualSceneId::Capture,
        title_zh: "确认完成截图",
        desc_zh: "确认当前选区或探测窗口截图并输出；选中文本标注时重新进入编辑",
        keywords: "capture confirm done enter edit text queren",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Enter"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-builtin-save",
        scene: ContextualSceneId::Capture,
        title_zh: "另存为图片文件",
        desc_zh: "将当前截图选区另存为本地图片（Ctrl+Shift+S 一键快速保存至默认目录）",
        keywords: "capture save as quick save baocun ctrl+s ctrl+shift+s",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+S", "Ctrl+Shift+S"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-builtin-esc",
        scene: ContextualSceneId::Capture,
        title_zh: "分级退出截图",
        desc_zh: "依次收起弹窗、退出文本或标注编辑，或直接取消当前截图会话",
        keywords: "capture cancel escape exit tuichu esc",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Esc"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-builtin-nudge",
        scene: ContextualSceneId::Capture,
        title_zh: "像素级移动光标或选区",
        desc_zh: "单次精准移动 1px（支持 WASD；按住 Shift 加速 10px 或微调选区右下尺寸）",
        keywords: "capture nudge move arrow wasd pixel resize weitiao shift",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Left", "Right", "Up", "Down"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-builtin-space",
        scene: ContextualSceneId::Capture,
        title_zh: "拖拽平移选区 / 暂停长截图",
        desc_zh: "拖拽框选时按住可整体平移选区；自动滚动长截图期间切换暂停或继续",
        keywords: "capture space pan drag scroll pause pingyi kongge",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Space"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-builtin-fullscreen",
        scene: ContextualSceneId::Capture,
        title_zh: "一键全屏选区",
        desc_zh: "立即选中整块冻结屏幕进入标注、贴图或保存",
        keywords: "capture select all fullscreen quanping ctrl+a",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+A"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-builtin-hierarchy",
        scene: ContextualSceneId::Capture,
        title_zh: "切换智能探测窗口层级",
        desc_zh: "未拉选区时在子控件与父窗口间逐级扩展（Shift+Tab 收缩，亦支持滚轮）",
        keywords: "capture window detect hierarchy tab wheel cengji",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Tab", "Shift+Tab"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-builtin-color",
        scene: ContextualSceneId::Capture,
        title_zh: "吸取并复制像素色值",
        desc_zh: "复制放大镜当前色值（轻按 Shift 循环切换 8 种颜色格式，Shift+C 复制互补色）",
        keywords: "capture color picker hex rgb quse c shift+c",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["C", "Shift+C"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-builtin-undo-redo",
        scene: ContextualSceneId::Capture,
        title_zh: "撤销 / 重做标注步骤",
        desc_zh: "撤销或重做画笔、箭头、马赛克与文字标注（Del 删除选中图元）",
        keywords: "capture markup undo redo delete chexiao chongzuo ctrl+z ctrl+y",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+Z", "Ctrl+Y"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "cap-builtin-hints",
        scene: ContextualSceneId::Capture,
        title_zh: "展开 / 收起画布快捷键提示卡",
        desc_zh: "在截图画布内按 ? 一键展开或折叠完整标注工具快捷键速查卡",
        keywords: "capture shortcut hints overlay help tishi question shift+/",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Shift+/"] },
        target_override: None,
    },

    // ═════════════════════════════════════════════════════════════════════════
    // 2. 桌面贴图 (10 条内置速查)
    // ═════════════════════════════════════════════════════════════════════════
    ContextualHotkeyEntry {
        id: "pin-builtin-zoom",
        scene: ContextualSceneId::Pin,
        title_zh: "放大 / 缩小贴图",
        desc_zh: "按 10% 步进缩放贴图窗口，同样支持鼠标滚轮或直接按 = / -（按住 Alt 精细 ±1%）",
        keywords: "pin zoom scale resize wheel suofang fangda suoxiao ctrl++ ctrl+- ctrl+=",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl++", "Ctrl+-"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "pin-builtin-reset",
        scene: ContextualSceneId::Pin,
        title_zh: "还原 100% 尺寸与不透明度",
        desc_zh: "一键将当前贴图恢复至原始 1:1 像素尺寸与 100% 不透明",
        keywords: "pin reset scale opacity 100% huanyuan chongzhi 0",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["0"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "pin-builtin-opacity",
        scene: ContextualSceneId::Pin,
        title_zh: "调节贴图不透明度",
        desc_zh: "按 [ / ] 逐级调透明度；也支持 Ctrl/Shift+滚轮无级调节或按数字 5~9 直设 50%~90%",
        keywords: "pin opacity alpha wheel transparency toumingdu gunlun",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["[", "]"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "pin-builtin-nudge",
        scene: ContextualSceneId::Pin,
        title_zh: "像素级微调贴图位置",
        desc_zh: "单次微移 1px 精准对齐窗口（支持 WASD；按住 Shift 加速 10px 移动）",
        keywords: "pin move nudge arrow wasd shift weizhi weitiao",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Left", "Right", "Up", "Down"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "pin-builtin-rotate",
        scene: ContextualSceneId::Pin,
        title_zh: "顺时针 / 逆时针旋转 90°",
        desc_zh: "原地正交旋转贴图画面（亦支持 H 水平翻转、V 垂直翻转）",
        keywords: "pin rotate flip xuanzhuan fanzhuan r shift+r h v",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["R", "Shift+R"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "pin-builtin-copy-save",
        scene: ContextualSceneId::Pin,
        title_zh: "复制贴图或文字 / 另存图片",
        desc_zh: "Ctrl+C 复制选中 OCR 文字或整张贴图（Ctrl+Shift+C 复制全文），Ctrl+S 另存图片",
        keywords: "pin copy save image text fuzhi baocun ctrl+c ctrl+s",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+C", "Ctrl+S"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "pin-builtin-ocr-translate",
        scene: ContextualSceneId::Pin,
        title_zh: "提取贴图文字 / 原位翻译",
        desc_zh: "Ctrl+T 提取贴图文字 (OCR)，Ctrl+Shift+T 原位翻译贴图文本（Tab 切换译文叠层）",
        keywords: "pin ocr translate text overlay shizi fanyi ctrl+t ctrl+shift+t",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+T", "Ctrl+Shift+T"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "pin-builtin-edit-crop",
        scene: ContextualSceneId::Pin,
        title_zh: "二次标注 / 贴图裁剪",
        desc_zh: "按 E 进入二次画笔标注，按 K 进入局部裁剪（Enter 确认）；按 F2 编辑贴图备注",
        keywords: "pin annotate markup crop note biaozhu caijian beizhu e k f2",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["E", "K"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "pin-builtin-fold-passthrough",
        scene: ContextualSceneId::Pin,
        title_zh: "折叠缩略条 / 鼠标穿透",
        desc_zh: "按 M 将贴图折叠为紧凑条，按 T 或 F4 切换鼠标点击穿透，按 P 切换窗口置顶",
        keywords: "pin fold collapse click-through topmost zhedie chuantou zhiding m t p",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["M", "T"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "pin-builtin-close",
        scene: ContextualSceneId::Pin,
        title_zh: "关闭贴图（或清除文字选区）",
        desc_zh: "已选字时先清除文字选区，再次按下关闭当前贴图（Del 亦可关闭）",
        keywords: "pin close dismiss escape delete guanbi esc ctrl+w",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Esc", "Ctrl+W"] },
        target_override: None,
    },

    // ═════════════════════════════════════════════════════════════════════════
    // 3. 全局搜索 (1 条可自定义 + 9 条内置速查 = 10 条)
    // ═════════════════════════════════════════════════════════════════════════
    ContextualHotkeyEntry {
        id: "srch-preview-sc",
        scene: ContextualSceneId::Search,
        title_zh: "搜索窗口内 · 快速预览键 (QuickLook)",
        desc_zh: "在搜索窗口选中文件时即时预览；保留键提醒：请勿绑定 Enter / Esc / 方向键",
        keywords: "search quicklook preview yulan alt+p",
        kind: ContextualBindingKind::EditableHotkey { setting_id: "srch-preview-sc", allow_single_key: true },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "srch-builtin-open",
        scene: ContextualSceneId::Search,
        title_zh: "打开选中文件或应用",
        desc_zh: "使用默认程序启动当前高亮条目（Shift+Enter 发起网页搜索或复制计算器结果）",
        keywords: "search open launch enter shift+enter dakai",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Enter"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "srch-builtin-reveal",
        scene: ContextualSceneId::Search,
        title_zh: "在文件管理器中定位",
        desc_zh: "打开文件所在目录并高亮定位（Ctrl+Shift+Enter 以管理员身份运行）",
        keywords: "search reveal folder explorer admin dingwei ctrl+enter",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+Enter"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "srch-builtin-props",
        scene: ContextualSceneId::Search,
        title_zh: "查看文件属性详情",
        desc_zh: "弹出当前选中文件或目录的元数据与系统属性面板",
        keywords: "search properties info detail shuxing alt+enter",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Alt+Enter"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "srch-builtin-tab",
        scene: ContextualSceneId::Search,
        title_zh: "采纳语法补全 / 切换分类",
        desc_zh: "输入搜索语法时按 Tab 补全；其余状态循环切换文件分类（Alt+1~9 直达分类）",
        keywords: "search tab category completion fenlei yufa shift+tab",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Tab", "Shift+Tab"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "srch-builtin-copy",
        scene: ContextualSceneId::Search,
        title_zh: "复制文件实体 / 复制完整路径",
        desc_zh: "Ctrl+C 复制选中文件到剪贴板，Ctrl+Shift+C 复制文件完整路径文本",
        keywords: "search copy file path fuzhi lujing ctrl+c ctrl+shift+c",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+C", "Ctrl+Shift+C"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "srch-builtin-space-preview",
        scene: ContextualSceneId::Search,
        title_zh: "列表空格快速预览",
        desc_zh: "方向键移至结果列表获焦后，轻按 Space 立即呼出或关闭 QuickLook 预览",
        keywords: "search space quicklook preview kongge yulan",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Space"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "srch-builtin-rename-del",
        scene: ContextualSceneId::Search,
        title_zh: "原地重命名 / 移入回收站",
        desc_zh: "按 F2 原地重命名选中项；结果列表获焦时按 Del 安全移入回收站",
        keywords: "search rename delete recycle f2 del chongmingming shanchu",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["F2", "Del"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "srch-builtin-scope-pin",
        scene: ContextualSceneId::Search,
        title_zh: "限定目录搜索 / 图片贴图",
        desc_zh: "Ctrl+Shift+F 限定至选中项所在文件夹搜索；Ctrl+T 将选中图片直接贴图到桌面",
        keywords: "search folder scope pin image mulu tietu ctrl+shift+f ctrl+t",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+Shift+F", "Ctrl+T"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "srch-builtin-rebuild-pin",
        scene: ContextualSceneId::Search,
        title_zh: "刷新重建索引 / 窗口置顶",
        desc_zh: "F5 或 Ctrl+R 触发索引刷新，Ctrl+P 切换窗口置顶，Ctrl+E 导出结果为 CSV",
        keywords: "search rebuild index refresh pin csv suoyin zhiding f5 ctrl+p",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["F5", "Ctrl+P"] },
        target_override: Some(("search", Some("service"))),
    },

    // ═════════════════════════════════════════════════════════════════════════
    // 4. 历史剪贴板 (8 条内置速查)
    // ═════════════════════════════════════════════════════════════════════════
    ContextualHotkeyEntry {
        id: "clip-builtin-paste",
        scene: ContextualSceneId::Clipboard,
        title_zh: "粘贴选中条目 / 纯文本粘贴",
        desc_zh: "Enter 粘贴当前或批量选中条目，Shift+Enter 去除富文本格式以纯文本粘贴",
        keywords: "clipboard paste plain text enter shift+enter zhantie chunwenben",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Enter", "Shift+Enter"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "clip-builtin-alt-digits",
        scene: ContextualSceneId::Clipboard,
        title_zh: "序号直贴第 1~9 条历史",
        desc_zh: "Alt+1~9 立即粘贴对应序号条目（叠加 Shift 为纯文本粘贴；非搜索态按 1~9 定位）",
        keywords: "clipboard quick paste digit alt+1 alt+9 xuhao zhitie",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Alt+1..9"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "clip-builtin-space",
        scene: ContextualSceneId::Clipboard,
        title_zh: "预览图片 / 切换多选勾选",
        desc_zh: "单选图片条目时打开看图器预览；多选模式或非图片条目按空格勾选批量操作",
        keywords: "clipboard space preview image multi select kongge yulan duoxuan",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Space"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "clip-builtin-search-note",
        scene: ContextualSceneId::Clipboard,
        title_zh: "聚焦搜索框 / 编辑条目备注",
        desc_zh: "Ctrl+F 随时聚焦顶部搜索框过滤历史，F2 零延迟为选中条目编辑自定义备注",
        keywords: "clipboard search filter note edit sousuo beizhu ctrl+f f2",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+F", "F2"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "clip-builtin-pin-order",
        scene: ContextualSceneId::Clipboard,
        title_zh: "置顶条目 / 调整置顶顺序",
        desc_zh: "Ctrl+P 置顶或取消置顶；Alt+Up / Down / Home 快速调整多条置顶记录排序",
        keywords: "clipboard pin order reorder zhiding paixu ctrl+p alt+up",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+P", "Alt+Up"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "clip-builtin-groups",
        scene: ContextualSceneId::Clipboard,
        title_zh: "切换分组标签",
        desc_zh: "Ctrl+Tab / Ctrl+Shift+Tab 或左右方向键在自定义分组间极速切换",
        keywords: "clipboard group tab switch fenzu qiehuan ctrl+tab left right",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+Tab", "Left", "Right"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "clip-builtin-del-undo",
        scene: ContextualSceneId::Clipboard,
        title_zh: "删除选中条目 / 撤销删除",
        desc_zh: "Del 删除当前或批量条目至回收站；撤销提示条显示期间按 Ctrl+Z 一键恢复",
        keywords: "clipboard delete trash undo shanchu chexiao del ctrl+z",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Del", "Ctrl+Z"] },
        target_override: Some(("clipboard", Some("privacy"))),
    },
    ContextualHotkeyEntry {
        id: "clip-builtin-queue-all",
        scene: ContextualSceneId::Clipboard,
        title_zh: "加入粘贴队列 / 全选当前列表",
        desc_zh: "非搜索态按 Q 将选中项加入粘贴队列，Ctrl+A 全选当前分组，Esc 收起面板",
        keywords: "clipboard queue select all escape duilie quanxuan q ctrl+a esc",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Q", "Ctrl+A"] },
        target_override: None,
    },

    // ═════════════════════════════════════════════════════════════════════════
    // 5. 待办清单 To Do (7 条内置速查)
    // ═════════════════════════════════════════════════════════════════════════
    ContextualHotkeyEntry {
        id: "todo-builtin-create",
        scene: ContextualSceneId::Todo,
        title_zh: "提交创建新待办任务",
        desc_zh: "在主窗口添加栏或极速录入窗输入任务后按 Enter 立即保存（支持 #标签 语法）",
        keywords: "todo add create task enter daiban xinjian",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Enter"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "todo-builtin-multiline",
        scene: ContextualSceneId::Todo,
        title_zh: "任务换行 / 极速连续录入",
        desc_zh: "主窗口添加栏内插入换行；极速录入弹窗内提交任务并保持窗口继续连续录入",
        keywords: "todo newline batch quick add shift+enter huanhang lianxu",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Shift+Enter"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "todo-builtin-topmost",
        scene: ContextualSceneId::Todo,
        title_zh: "保持在顶部（画中画微窗）",
        desc_zh: "一键切换紧凑置顶单栏微窗模式，再按无损恢复原始窗口尺寸与位置",
        keywords: "todo topmost compact pip pin zhiding alt+up",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Alt+Up"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "todo-builtin-myday",
        scene: ContextualSceneId::Todo,
        title_zh: "加入 / 移出「我的一天」",
        desc_zh: "非文本输入态下快速切换当前选中任务的「我的一天」专注标记",
        keywords: "todo my day today toggle wodeyitian ctrl+t",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+T"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "todo-builtin-paste-attach",
        scene: ContextualSceneId::Todo,
        title_zh: "粘贴剪贴板截图或文件附件",
        desc_zh: "非文本输入态下将剪贴板图片或已复制文件自动托管并挂载为选中任务附件",
        keywords: "todo paste attachment screenshot file fujian ctrl+v",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+V"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "todo-builtin-rename-del",
        scene: ContextualSceneId::Todo,
        title_zh: "重命名当前清单 / 删除选中任务",
        desc_zh: "非文本输入态下按 F2 重命名自定义清单，按 Del 删除当前选中任务",
        keywords: "todo rename list delete task f2 del chongmingming shanchu",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["F2", "Del"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "todo-builtin-esc",
        scene: ContextualSceneId::Todo,
        title_zh: "逐级关闭浮层与释放焦点",
        desc_zh: "依次关闭浮卡菜单、取消重命名、退出输入焦点、收起侧栏抽屉或关闭详情栏",
        keywords: "todo escape dismiss close detail drawer esc guanbi",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Esc"] },
        target_override: None,
    },

    // ═════════════════════════════════════════════════════════════════════════
    // 6. Picasa 看图器 (9 条内置速查)
    // ═════════════════════════════════════════════════════════════════════════
    ContextualHotkeyEntry {
        id: "viewer-builtin-nav",
        scene: ContextualSceneId::PicasaViewer,
        title_zh: "上一张 / 下一张图片",
        desc_zh: "在同目录图片间极速切换（亦支持 A / D、J / K、Home / End 及缩略图栏滚轮）",
        keywords: "picasa viewer prev next image left right qietu shangyizhang xiayizhang",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Left", "Right"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "viewer-builtin-zoom",
        scene: ContextualSceneId::PicasaViewer,
        title_zh: "放大 / 缩小视图",
        desc_zh: "按 + / - 或 Up / Down 缩放（PgUp / PgDn 跨步缩放；画布滚轮以光标为中心缩放）",
        keywords: "picasa viewer zoom scale wheel suofang fangda suoxiao + -",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["+", "-"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "viewer-builtin-actual-size",
        scene: ContextualSceneId::PicasaViewer,
        title_zh: "1:1 原始像素 / 适应窗口",
        desc_zh: "在 100% 原始像素尺寸与自适应窗口大小之间一键切换（按 W 适配宽度）",
        keywords: "picasa viewer actual size 1:1 fit width yuanshi 1 0 w",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["1", "0"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "viewer-builtin-rotate",
        scene: ContextualSceneId::PicasaViewer,
        title_zh: "顺时针 / 逆时针旋转 90°",
        desc_zh: "按 E 或 Ctrl+R 顺时针旋转，按 Q 或 Ctrl+Shift+R 逆时针旋转（H / V 水平垂直翻转）",
        keywords: "picasa viewer rotate flip xuanzhuan fanzhuan e q ctrl+r h v",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["E", "Q"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "viewer-builtin-fullscreen",
        scene: ContextualSceneId::PicasaViewer,
        title_zh: "切换全屏看图",
        desc_zh: "在沉浸全屏与浮动看图模式间切换（F5 开关幻灯片，B 切换背景衬色）",
        keywords: "picasa viewer fullscreen slideshow backdrop quanping enter f11 f5",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Enter", "F11"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "viewer-builtin-space",
        scene: ContextualSceneId::PicasaViewer,
        title_zh: "动图播放暂停 / 幻灯片控制",
        desc_zh: "GIF / WebP / APNG 动图下切换播放暂停（, / . 逐帧步进，S 调倍速）；静态图开关幻灯片",
        keywords: "picasa viewer space gif animation play pause slideshow dongtu bofang",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Space"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "viewer-builtin-pin-ocr",
        scene: ContextualSceneId::PicasaViewer,
        title_zh: "贴图到桌面 / 识别图片文字",
        desc_zh: "按 P 将当前图片贴图到桌面置顶，按 T 或 Ctrl+Shift+O 提取图片文字，Ctrl+P 打印",
        keywords: "picasa viewer pin ocr print tietu shizi dayin p t ctrl+p",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["P", "T"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "viewer-builtin-copy-save",
        scene: ContextualSceneId::PicasaViewer,
        title_zh: "复制图片 / 导出当前帧",
        desc_zh: "Ctrl+C 复制图像像素（Ctrl+Shift+C 复制路径），Ctrl+S 导出 PNG，F 在文件夹定位",
        keywords: "picasa viewer copy save export reveal fuzhi daochu ctrl+c ctrl+s f",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+C", "Ctrl+S"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "viewer-builtin-del-esc",
        scene: ContextualSceneId::PicasaViewer,
        title_zh: "移入回收站 / 关闭看图器",
        desc_zh: "Del 将当前图片移入回收站；Esc 在幻灯片态先退出放映，再次按下关闭看图器",
        keywords: "picasa viewer delete recycle close escape shanchu guanbi del esc",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Del", "Esc"] },
        target_override: None,
    },

    // ═════════════════════════════════════════════════════════════════════════
    // 7. QuickLook 预览 (9 条内置速查)
    // ═════════════════════════════════════════════════════════════════════════
    ContextualHotkeyEntry {
        id: "ql-builtin-close",
        scene: ContextualSceneId::QuickLook,
        title_zh: "关闭预览（音频下空格播控）",
        desc_zh: "按 Space 或 Esc 瞬间收起预览（音频预览中 Space 切换播控；搜索栏打开时 Esc 先关搜索）",
        keywords: "quicklook space escape close audio play pause yulan guanbi kongge",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Space", "Esc"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "ql-builtin-step",
        scene: ContextualSceneId::QuickLook,
        title_zh: "切换同目录文件 / PDF 翻页",
        desc_zh: "普通文件下切换上一项或下一项，PDF / PPT 下翻页（Alt/Ctrl+Up/Down 强制切换文件）",
        keywords: "quicklook sibling prev next file pdf page left right qiehuan fanye",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Left", "Right"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "ql-builtin-open",
        scene: ContextualSceneId::QuickLook,
        title_zh: "默认程序打开 / 打开所在目录",
        desc_zh: "Enter 使用系统默认程序打开并隐藏预览，Ctrl+Enter 在资源管理器中定位该文件",
        keywords: "quicklook open reveal folder enter ctrl+enter dakai dingwei",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Enter", "Ctrl+Enter"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "ql-builtin-find",
        scene: ContextualSceneId::QuickLook,
        title_zh: "页内查找关键词",
        desc_zh: "在代码、Markdown、文档、表格、目录或压缩包预览中唤起查找（Enter / Shift+Enter 跳转）",
        keywords: "quicklook find search text chazhao sousuo ctrl+f",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+F"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "ql-builtin-copy",
        scene: ContextualSceneId::QuickLook,
        title_zh: "复制图片像素或文件路径",
        desc_zh: "图片类文件复制图像像素到剪贴板，其余文件复制完整路径",
        keywords: "quicklook copy image path fuzhi lujing ctrl+c",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["Ctrl+C"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "ql-builtin-zoom",
        scene: ContextualSceneId::QuickLook,
        title_zh: "缩放图片、PDF 或代码字号",
        desc_zh: "+ / - 缩放、0 重置 100%（代码/文档配合 Ctrl 调字号，图片按 1 切换 1x/2x）",
        keywords: "quicklook zoom scale font pdf image suofang + - 0",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["+", "-", "0"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "ql-builtin-rotate-pin",
        scene: ContextualSceneId::QuickLook,
        title_zh: "图片旋转 / 贴图或窗口置顶",
        desc_zh: "图片预览下 R / Shift+R 旋转（H / V 翻转、T 切底色），P 贴图到桌面或切换窗口置顶",
        keywords: "quicklook rotate flip pin topmost xuanzhuan tietu zhiding r p",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["R", "P"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "ql-builtin-code-modes",
        scene: ContextualSceneId::QuickLook,
        title_zh: "自动换行 / 源码与渲染视图切换",
        desc_zh: "代码预览下 W 或 Alt+Z 切换自动换行、L 显隐行号；Markdown/CSV/HTML/二进制按 M 切源码",
        keywords: "quicklook word wrap line number markdown source hex huanhang yuanma w m",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["W", "M"] },
        target_override: None,
    },
    ContextualHotkeyEntry {
        id: "ql-builtin-max-back",
        scene: ContextualSceneId::QuickLook,
        title_zh: "切换最大化 / 返回上级目录",
        desc_zh: "F11 切换预览窗口最大化；在文件夹或压缩包穿透浏览时按 Backspace 返回上一层",
        keywords: "quicklook maximize back folder archive zuidahua fanhui f11 backspace",
        kind: ContextualBindingKind::BuiltinReadOnly { key_combos: &["F11", "Backspace"] },
        target_override: None,
    },
];

/// 按场景枚举收集对应的全部功能内快捷键条目
pub(super) fn entries_for_scene(scene: ContextualSceneId) -> Vec<&'static ContextualHotkeyEntry> {
    CONTEXTUAL_HOTKEY_CATALOG
        .iter()
        .filter(|e| e.scene == scene)
        .collect()
}

/// 穿透检索匹配：同时覆盖本地化标题、说明、作用域、场景名、ASCII 索引关键词及实时/内置按键组合
pub(super) fn matches_contextual_query(
    entry: &ContextualHotkeyEntry,
    query_lower: &str,
    live_shortcut: Option<&str>,
) -> bool {
    let q = query_lower.trim();
    if q.is_empty() {
        return true;
    }
    let scene_spec = find_contextual_scene(entry.scene);
    let scope_zh = entry.scope_zh();
    if entry.id.to_ascii_lowercase().contains(q)
        || entry.title_zh.to_ascii_lowercase().contains(q)
        || entry.desc_zh.to_ascii_lowercase().contains(q)
        || scope_zh.to_ascii_lowercase().contains(q)
        || entry.keywords.to_ascii_lowercase().contains(q)
        || scene_spec.title_zh.to_ascii_lowercase().contains(q)
    {
        return true;
    }
    if i18n::tr_zh_str(entry.title_zh).to_ascii_lowercase().contains(q)
        || i18n::tr_zh_str(entry.desc_zh).to_ascii_lowercase().contains(q)
        || i18n::tr_zh_str(scope_zh).to_ascii_lowercase().contains(q)
        || i18n::tr_zh_str(scene_spec.title_zh).to_ascii_lowercase().contains(q)
    {
        return true;
    }
    if let Some(sc) = live_shortcut {
        if sc.to_ascii_lowercase().contains(q) {
            return true;
        }
    }
    if let ContextualBindingKind::BuiltinReadOnly { key_combos } = entry.kind {
        if key_combos
            .iter()
            .any(|combo| combo.to_ascii_lowercase().contains(q))
        {
            return true;
        }
    }
    false
}

/// 将任意全局热键原始名（`HOTKEY_CATALOG.raw_name`）解析为精确的目标设置页与子页签（决策 4A SSOT）
pub(super) fn resolve_global_hotkey_target_page(
    raw_name: &str,
) -> (&'static str, Option<&'static str>) {
    match raw_name {
        "Screenshot"
        | "Repeat Last Capture"
        | "Quick Fullscreen Capture"
        | "Quick Window Capture"
        | "Quick Pin Capture"
        | "Quick Copy Capture"
        | "Quick OCR Capture"
        | "Quick Translate Capture"
        | "Delayed Capture" => ("capture", Some("screenshot")),
        "Pin Paste" | "Pin Toggle" | "Pin Hide All" | "Pin Arrange" | "Pin Undo Close" => {
            ("capture", Some("pin_region"))
        }
        "Record"
        | "Quick Fullscreen Record"
        | "Record Pause"
        | "Record Snapshot"
        | "Mute System Audio"
        | "Mute Microphone" => ("capture", Some("recording")),
        "OCR" => ("ocr", Some("recognize")),
        "Translate Selection"
        | "Translate In-Place"
        | "Convert Chinese Script"
        | "Open Translator" => ("ocr", Some("translate")),
        "Toggle Clipboard"
        | "Paste Queue Next"
        | "Toggle Paste Queue Recording"
        | "Paste Queue Auto-Fill Tab" => ("clipboard", Some("behavior")),
        "Toggle Search" | "Search In Current Folder" => ("search", Some("general")),
        "Super Panel" => ("workflows", None),
        "Open To Do" | "Quick Add Todo" => ("todo", None),
        "Dialog Quick Jump" | "Dialog Inline Search" => ("dialog_enhancer", Some("behavior")),
        "WindowKit: Open Workspace Hub" => ("window_manager", Some("workspaces")),
        "WindowKit: Open Quick Switch" => ("window_manager", Some("quick_switch")),
        "WindowKit: Open Layout Editor"
        | "WindowKit: Move Next Zone"
        | "WindowKit: Move Prev Zone"
        | "WindowKit: Restore From Zone" => ("window_manager", Some("snap_zones")),
        other if other.starts_with("WindowKit: Layout Hotkey ") => {
            ("window_manager", Some("snap_zones"))
        }
        other if other.starts_with("WindowKit:") => ("window_manager", Some("utilities")),
        "Toggle Spotlight" => ("spotlight", Some("focus")),
        "Toggle Screen Annotator" => ("spotlight", Some("annotator")),
        "Toggle Keycast" => ("keycast", None),
        "Pause Gestures" | "Toggle Gestures" => ("gesture", Some("algorithm")),
        other => {
            let (dom, _) = classify_hotkey_domain_and_rank(other);
            match dom {
                HotkeyDomainId::Core => ("general", None),
                HotkeyDomainId::PasteQueue => ("clipboard", Some("behavior")),
                HotkeyDomainId::PinOcr => ("capture", Some("pin_region")),
                HotkeyDomainId::Recording => ("capture", Some("recording")),
                HotkeyDomainId::Dialog => ("dialog_enhancer", Some("behavior")),
                HotkeyDomainId::WindowManager => ("window_manager", Some("snap_zones")),
                HotkeyDomainId::Input => ("gesture", Some("rules")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use gpui_kit::AssetSource as _;
    use tools3000_settings_model::{
        find_page_by_id, find_setting_by_id, HOTKEY_CATALOG, PAGE_TABS,
    };

    use super::*;
    use crate::assets_icons::{t3k_icon_path, Tools3000Assets};

    #[test]
    fn all_seven_scenes_are_populated_with_unique_ids_and_valid_icons() {
        assert_eq!(CONTEXTUAL_SCENES.len(), 7);
        let mut seen_ids = HashSet::new();
        for scene in CONTEXTUAL_SCENES {
            let list = entries_for_scene(scene.id);
            assert!(
                !list.is_empty(),
                "scene {:?} must have contextual shortcut entries",
                scene.id
            );
            let icon_path = t3k_icon_path(scene.icon);
            assert!(
                Tools3000Assets.load(icon_path.as_ref()).unwrap().is_some(),
                "missing embedded svg for scene {:?}: {}",
                scene.id,
                scene.icon
            );
            for entry in list {
                assert!(
                    seen_ids.insert(entry.id),
                    "duplicate contextual hotkey id: {}",
                    entry.id
                );
            }
        }
        assert_eq!(seen_ids.len(), CONTEXTUAL_HOTKEY_CATALOG.len());
    }

    #[test]
    fn editable_and_builtin_entries_maintain_strict_invariants() {
        let editable_count = CONTEXTUAL_HOTKEY_CATALOG
            .iter()
            .filter(|e| e.is_editable())
            .count();
        let builtin_count = CONTEXTUAL_HOTKEY_CATALOG
            .iter()
            .filter(|e| !e.is_editable())
            .count();
        assert_eq!(
            editable_count, 7,
            "all 7 existing editable contextual settings must stay wired"
        );
        assert!(
            builtin_count >= 50,
            "must cover rich verified builtin shortcuts across 7 scenes"
        );

        for entry in CONTEXTUAL_HOTKEY_CATALOG {
            match entry.kind {
                ContextualBindingKind::EditableHotkey { setting_id, .. }
                | ContextualBindingKind::EditableChoice { setting_id } => {
                    assert!(
                        find_setting_by_id(setting_id).is_some(),
                        "editable contextual entry '{}' points to unknown setting_id '{}'",
                        entry.id,
                        setting_id
                    );
                }
                ContextualBindingKind::BuiltinReadOnly { key_combos } => {
                    assert!(
                        !key_combos.is_empty(),
                        "builtin entry '{}' must declare at least one key combo",
                        entry.id
                    );
                    for combo in key_combos {
                        assert!(
                            !combo.trim().is_empty(),
                            "builtin entry '{}' has blank combo",
                            entry.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn all_contextual_and_global_target_pages_align_with_settings_schema() {
        for scene in CONTEXTUAL_SCENES {
            assert!(
                find_page_by_id(scene.target_page).is_some(),
                "invalid scene target_page: {}",
                scene.target_page
            );
            if let Some(sub) = scene.target_sub_tab {
                assert!(
                    PAGE_TABS
                        .iter()
                        .any(|t| t.page_id == scene.target_page && t.id == sub),
                    "invalid scene sub_tab {}/{}",
                    scene.target_page,
                    sub
                );
            }
        }

        for entry in CONTEXTUAL_HOTKEY_CATALOG {
            let (target_page, target_sub_tab) = entry.resolve_target_page();
            assert!(
                find_page_by_id(target_page).is_some(),
                "invalid contextual target_page '{}' for '{}'",
                target_page,
                entry.id
            );
            if let Some(sub) = target_sub_tab {
                assert!(
                    PAGE_TABS
                        .iter()
                        .any(|t| t.page_id == target_page && t.id == sub),
                    "invalid contextual sub_tab '{}/{}' for '{}'",
                    target_page,
                    sub,
                    entry.id
                );
            }
        }

        for hk in HOTKEY_CATALOG {
            let (page, sub_tab) = resolve_global_hotkey_target_page(hk.raw_name);
            assert!(
                find_page_by_id(page).is_some(),
                "global hotkey '{}' mapped to invalid page '{}'",
                hk.raw_name,
                page
            );
            if let Some(sub) = sub_tab {
                assert!(
                    PAGE_TABS.iter().any(|t| t.page_id == page && t.id == sub),
                    "global hotkey '{}' mapped to invalid sub_tab '{}/{}'",
                    hk.raw_name,
                    page,
                    sub
                );
            }
        }
        assert_eq!(
            resolve_global_hotkey_target_page("WindowKit: Layout Hotkey 3"),
            ("window_manager", Some("snap_zones"))
        );
    }

    #[test]
    fn penetrating_search_matches_titles_scopes_builtin_keys_and_live_overrides() {
        let pin_zoom = CONTEXTUAL_HOTKEY_CATALOG
            .iter()
            .find(|e| e.id == "pin-builtin-zoom")
            .unwrap();
        assert!(matches_contextual_query(pin_zoom, "", None));
        assert!(matches_contextual_query(pin_zoom, "ctrl++", None));
        assert!(matches_contextual_query(pin_zoom, "滚轮", None));
        assert!(matches_contextual_query(pin_zoom, "仅贴图窗口", None));
        assert!(!matches_contextual_query(pin_zoom, "quicklook", None));

        let cap_pin = CONTEXTUAL_HOTKEY_CATALOG
            .iter()
            .find(|e| e.id == "cap-sc-pin")
            .unwrap();
        assert!(matches_contextual_query(cap_pin, "f9", Some("Ctrl+F9")));
        assert!(!matches_contextual_query(cap_pin, "f9", Some("Ctrl+T")));

        // 跨全部 7 大场景检索 "esc" 应同时命中截图、贴图、待办、看图器、QuickLook 等多场景
        let esc_scenes: HashSet<ContextualSceneId> = CONTEXTUAL_HOTKEY_CATALOG
            .iter()
            .filter(|e| matches_contextual_query(e, "esc", None))
            .map(|e| e.scene)
            .collect();
        assert!(esc_scenes.contains(&ContextualSceneId::Capture));
        assert!(esc_scenes.contains(&ContextualSceneId::Pin));
        assert!(esc_scenes.contains(&ContextualSceneId::Todo));
        assert!(esc_scenes.contains(&ContextualSceneId::PicasaViewer));
        assert!(esc_scenes.contains(&ContextualSceneId::QuickLook));
    }
}
