use super::ChoiceOption;


// ── 选项常量表（100% 与 C++ 后端白名单枚举一一对齐） ──────────────────────────
pub(super) const FULLSCREEN_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "smart", label_key: "", fallback_zh: "智能避让", fallback_en: "Smart" },
    ChoiceOption { value: "strict_all", label_key: "", fallback_zh: "严格全避让", fallback_en: "Strict All" },
    ChoiceOption { value: "gesture_only", label_key: "", fallback_zh: "仅避让手势", fallback_en: "Gestures Only" },
    ChoiceOption { value: "off", label_key: "", fallback_zh: "关闭避让", fallback_en: "Off" },
];
pub(super) const REGION_CHOICES: &[ChoiceOption] = &[ ChoiceOption { value: "auto", label_key: "general.regionAuto", fallback_zh: "跟随系统地区", fallback_en: "System region" }, ChoiceOption { value: "global", label_key: "general.regionGlobal", fallback_zh: "全球通用", fallback_en: "Global" },
    ChoiceOption { value: "CN", label_key: "general.regionChina", fallback_zh: "中国大陆", fallback_en: "Mainland China" }, ChoiceOption { value: "JP", label_key: "general.regionJapan", fallback_zh: "日本", fallback_en: "Japan" },
];
/// 对齐 UiI18n.h 的 auto + 16 官方语种
pub(super) const UI_LANGUAGE_CHOICES: &[ChoiceOption] = &[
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
pub(super) const FONT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "内置思源黑体 500", fallback_en: "Bundled Noto Sans SC" },
    ChoiceOption { value: "system", label_key: "", fallback_zh: "系统默认字体", fallback_en: "System Default" },
];
pub(super) const UI_SCALE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "智能高分屏自适应", fallback_en: "Auto (HiDPI Smart)" },
    ChoiceOption { value: "90", label_key: "", fallback_zh: "90% 紧凑", fallback_en: "90% Compact" },
    ChoiceOption { value: "100", label_key: "", fallback_zh: "100% 标准", fallback_en: "100% Standard" },
    ChoiceOption { value: "110", label_key: "", fallback_zh: "110% 舒适", fallback_en: "110% Comfortable" },
    ChoiceOption { value: "115", label_key: "", fallback_zh: "115% 较大", fallback_en: "115% Large" },
    ChoiceOption { value: "125", label_key: "", fallback_zh: "125% 大号", fallback_en: "125% Larger" },
    ChoiceOption { value: "135", label_key: "", fallback_zh: "135% 特大", fallback_en: "135% Extra Large" },
    ChoiceOption { value: "150", label_key: "", fallback_zh: "150% 极大", fallback_en: "150% Maximum" },
];
pub(super) const TRAY_THEME_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "system", label_key: "", fallback_zh: "跟随系统", fallback_en: "System" },
    ChoiceOption { value: "light", label_key: "", fallback_zh: "浅色", fallback_en: "Light" },
    ChoiceOption { value: "dark", label_key: "", fallback_zh: "深色", fallback_en: "Dark" },
    ChoiceOption { value: "color", label_key: "", fallback_zh: "原彩标志", fallback_en: "Brand Color" },
];
pub(super) const TRAY_CLICK_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "double_click", label_key: "", fallback_zh: "双击打开设置", fallback_en: "Double-Click Settings" },
    ChoiceOption { value: "open_settings", label_key: "", fallback_zh: "单击打开设置", fallback_en: "Open Settings" },
    ChoiceOption { value: "open_menu", label_key: "", fallback_zh: "单击弹出托盘菜单", fallback_en: "Open Tray Menu" },
    ChoiceOption { value: "trigger_feature", label_key: "", fallback_zh: "单击直达快捷功能", fallback_en: "Trigger Feature" },
];
pub(super) const TRAY_FEATURE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "screenshot", label_key: "", fallback_zh: "区域截图", fallback_en: "Screenshot" },
    ChoiceOption { value: "recording", label_key: "", fallback_zh: "屏幕录制", fallback_en: "Recording" },
    ChoiceOption { value: "ocr", label_key: "", fallback_zh: "截屏 OCR", fallback_en: "OCR" },
    ChoiceOption { value: "pin_paste", label_key: "", fallback_zh: "剪贴板贴图", fallback_en: "Pin Paste" },
    ChoiceOption { value: "clipboard", label_key: "", fallback_zh: "历史剪贴板", fallback_en: "Clipboard" },
    ChoiceOption { value: "search", label_key: "", fallback_zh: "全局搜索", fallback_en: "Instant Search" },
    ChoiceOption { value: "translate", label_key: "", fallback_zh: "快速翻译", fallback_en: "Translate" },
    ChoiceOption { value: "pause_gesture", label_key: "", fallback_zh: "暂停/恢复手势", fallback_en: "Toggle Gesture" },
];
pub(super) const LOG_LEVEL_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "trace", label_key: "", fallback_zh: "TRACE", fallback_en: "TRACE" },
    ChoiceOption { value: "debug", label_key: "", fallback_zh: "DEBUG", fallback_en: "DEBUG" },
    ChoiceOption { value: "info", label_key: "", fallback_zh: "INFO", fallback_en: "INFO" },
    ChoiceOption { value: "warn", label_key: "", fallback_zh: "WARN", fallback_en: "WARN" },
    ChoiceOption { value: "error", label_key: "", fallback_zh: "ERROR", fallback_en: "ERROR" },
];
pub(super) const LOG_DAYS_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "3", label_key: "", fallback_zh: "3 天", fallback_en: "3 Days" },
    ChoiceOption { value: "7", label_key: "", fallback_zh: "7 天", fallback_en: "7 Days" },
    ChoiceOption { value: "14", label_key: "", fallback_zh: "14 天", fallback_en: "14 Days" },
    ChoiceOption { value: "30", label_key: "", fallback_zh: "30 天", fallback_en: "30 Days" },
    ChoiceOption { value: "0", label_key: "", fallback_zh: "永久保留", fallback_en: "Keep Forever" },
];
pub(super) const CAP_FORMAT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "png", label_key: "", fallback_zh: "PNG", fallback_en: "PNG" },
    ChoiceOption { value: "jpg", label_key: "", fallback_zh: "JPG", fallback_en: "JPG" },
    ChoiceOption { value: "webp", label_key: "", fallback_zh: "WebP", fallback_en: "WebP" },
    ChoiceOption { value: "bmp", label_key: "", fallback_zh: "BMP", fallback_en: "BMP" },
];
pub(super) const CAP_AFTER_SELECT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "toolbar", label_key: "", fallback_zh: "停留在工具栏（默认）", fallback_en: "Stay on Toolbar (Default)" },
    ChoiceOption { value: "copy", label_key: "", fallback_zh: "立即复制到剪贴板并退出", fallback_en: "Copy to Clipboard & Exit" },
    ChoiceOption { value: "pin", label_key: "", fallback_zh: "立即屏幕贴图", fallback_en: "Pin to Screen Immediately" },
    ChoiceOption { value: "ocr", label_key: "", fallback_zh: "立即提取文字 (OCR)", fallback_en: "Extract Text (OCR) Immediately" },
    ChoiceOption { value: "translate", label_key: "", fallback_zh: "立即翻译选区", fallback_en: "Translate Selection Immediately" },
];
pub(super) const CAP_ELEMENT_DETECT_GRANULARITY_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "standard", label_key: "", fallback_zh: "标准区块（推荐，不抓小碎控件）", fallback_en: "Standard Blocks (Recommended)" },
    ChoiceOption { value: "fine", label_key: "", fallback_zh: "精细控件（前端/设计）", fallback_en: "Fine Controls (Frontend / Design)" },
];
pub(super) const CAP_OVERLAY_RENDERER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "capture.overlayRendererAuto", fallback_zh: "自动（推荐）", fallback_en: "Auto (Recommended)" },
    ChoiceOption { value: "dcomp", label_key: "capture.overlayRendererDcomp", fallback_zh: "DirectComposition 硬件", fallback_en: "DirectComposition" },
    ChoiceOption { value: "software", label_key: "capture.overlayRendererSoftware", fallback_zh: "软件兼容 (D2D)", fallback_en: "Software (D2D)" },
];
pub(super) const CAP_FLOATING_OVERLAY_STYLE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "solid", label_key: "capture.floatingOverlayStyleSolid", fallback_zh: "纯净实底（默认）", fallback_en: "Solid Surface (Default)" },
    ChoiceOption { value: "frosted", label_key: "capture.floatingOverlayStyleFrosted", fallback_zh: "光学毛玻璃", fallback_en: "Frosted Glass" },
];
pub(super) const CAP_REANNOTATE_CLIPBOARD_POLICY_CHOICES: &[ChoiceOption] = &[
    ChoiceOption {
        value: "append",
        label_key: "capture.reannotateClipboardAppend",
        fallback_zh: "追加为新记录（默认）",
        fallback_en: "Append as New Entry (Default)",
    },
    ChoiceOption {
        value: "replace_base",
        label_key: "capture.reannotateClipboardReplaceBase",
        fallback_zh: "按底图覆盖仅留最新",
        fallback_en: "Replace Latest by Base Image",
    },
];
pub(super) const BEAUTY_STYLE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption {
        value: "canvas",
        label_key: "capture.beautyStyleCanvas",
        fallback_zh: "画布衬底",
        fallback_en: "Canvas",
    },
    ChoiceOption {
        value: "macos_window",
        label_key: "capture.beautyStyleMacosWindow",
        fallback_zh: "macOS 窗口",
        fallback_en: "macOS Window",
    },
    ChoiceOption {
        value: "minimal_frame",
        label_key: "capture.beautyStyleMinimalFrame",
        fallback_zh: "极简边影",
        fallback_en: "Minimal Frame",
    },
    ChoiceOption {
        value: "torn_edge",
        label_key: "capture.beautyStyleTornEdge",
        fallback_zh: "撕裂边缘",
        fallback_en: "Torn Edge",
    },
];
pub(super) const BEAUTY_TORN_EDGES_CHOICES: &[ChoiceOption] = &[
    ChoiceOption {
        value: "2",
        label_key: "capture.beautyTornBottom",
        fallback_zh: "底边",
        fallback_en: "Bottom",
    },
    ChoiceOption {
        value: "1",
        label_key: "capture.beautyTornTop",
        fallback_zh: "顶边",
        fallback_en: "Top",
    },
    ChoiceOption {
        value: "4",
        label_key: "capture.beautyTornLeft",
        fallback_zh: "左边",
        fallback_en: "Left",
    },
    ChoiceOption {
        value: "8",
        label_key: "capture.beautyTornRight",
        fallback_zh: "右边",
        fallback_en: "Right",
    },
    ChoiceOption {
        value: "3",
        label_key: "capture.beautyTornTopBottom",
        fallback_zh: "上下双边",
        fallback_en: "Top & Bottom",
    },
    ChoiceOption {
        value: "12",
        label_key: "capture.beautyTornLeftRight",
        fallback_zh: "左右双边",
        fallback_en: "Left & Right",
    },
    ChoiceOption {
        value: "15",
        label_key: "capture.beautyTornAll",
        fallback_zh: "四边",
        fallback_en: "All Edges",
    },
];
pub(super) const BEAUTY_MAC_THEME_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "自适应图片明暗", fallback_en: "Auto" },
    ChoiceOption { value: "light", label_key: "", fallback_zh: "浅色窗口栏", fallback_en: "Light" },
    ChoiceOption { value: "dark", label_key: "", fallback_zh: "深色窗口栏", fallback_en: "Dark" },
];
/// 对齐 CapturePage.tsx 与 src/capture/PluginEntry.cpp 的 8 大渐变美学背景预设
pub(super) const BEAUTY_THEME_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "sunrise_coral", label_key: "", fallback_zh: "晨曦珊瑚", fallback_en: "Sunrise Coral" },
    ChoiceOption { value: "aurora_purple", label_key: "", fallback_zh: "极光紫境", fallback_en: "Aurora Purple" },
    ChoiceOption { value: "emerald_sea", label_key: "", fallback_zh: "翡翠碧海", fallback_en: "Emerald Sea" },
    ChoiceOption { value: "obsidian_dark", label_key: "", fallback_zh: "曜石深邃", fallback_en: "Obsidian Dark" },
    ChoiceOption { value: "minimal_light", label_key: "", fallback_zh: "极简素白", fallback_en: "Minimal Light" },
    ChoiceOption { value: "airy_glacier", label_key: "", fallback_zh: "清透冰川", fallback_en: "Airy Glacier" },
    ChoiceOption { value: "dusk_mountains", label_key: "", fallback_zh: "暮色远山", fallback_en: "Dusk Mountains" },
    ChoiceOption { value: "misty_lake_dawn", label_key: "", fallback_zh: "薄雾湖晨", fallback_en: "Misty Lake Dawn" },
];
pub(super) const PIN_INTERACT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "text_first", label_key: "", fallback_zh: "选字优先", fallback_en: "Text First" },
    ChoiceOption { value: "drag_first", label_key: "", fallback_zh: "拖动优先", fallback_en: "Drag First" },
];
pub(super) const PIN_BORDER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "soft_glow", label_key: "", fallback_zh: "柔和流光", fallback_en: "Soft Glow" },
    ChoiceOption { value: "vivid_glow", label_key: "", fallback_zh: "高对比鲜亮", fallback_en: "Vivid Glow" },
    ChoiceOption { value: "shadow_only", label_key: "", fallback_zh: "仅立体阴影", fallback_en: "Shadow Only" },
    ChoiceOption { value: "none", label_key: "", fallback_zh: "无边框（纯图）", fallback_en: "None (Borderless)" },
];
pub(super) const PIN_GROUP_BAR_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "off", label_key: "", fallback_zh: "隐藏（默认）", fallback_en: "Hidden (Default)" },
    ChoiceOption { value: "auto_peek", label_key: "", fallback_zh: "按需浮现（切组或触顶）", fallback_en: "Auto-Peek (Group / Top Edge)" },
    ChoiceOption { value: "always", label_key: "", fallback_zh: "始终置顶显示", fallback_en: "Always Visible" },
];
pub(super) const PIN_DBLCLICK_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "edit", label_key: "", fallback_zh: "进入标注编辑", fallback_en: "Annotate" },
    ChoiceOption { value: "fold", label_key: "", fallback_zh: "折叠/展开缩略", fallback_en: "Fold / Unfold" },
    ChoiceOption { value: "close", label_key: "", fallback_zh: "关闭贴图", fallback_en: "Close Pin" },
];
pub(super) const PIN_TOOLBAR_TRIGGER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "hover", label_key: "", fallback_zh: "悬停显示", fallback_en: "On Hover" },
    ChoiceOption { value: "click", label_key: "", fallback_zh: "单击显隐", fallback_en: "Click to Toggle" },
    ChoiceOption { value: "never", label_key: "", fallback_zh: "始终隐藏", fallback_en: "Always Hidden" },
];
pub(super) const PIN_FOLD_THUMBNAIL_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption {
        value: "smart",
        label_key: "capture.pinFoldThumbnailModeSmart",
        fallback_zh: "智能完整缩略（推荐）",
        fallback_en: "Smart Full Thumbnail (Recommended)",
    },
    ChoiceOption {
        value: "full",
        label_key: "capture.pinFoldThumbnailModeFull",
        fallback_zh: "完整原图（零裁切）",
        fallback_en: "Full Image (No Crop)",
    },
    ChoiceOption {
        value: "corner",
        label_key: "capture.pinFoldThumbnailModeCorner",
        fallback_zh: "局部一角（裁剪左上角）",
        fallback_en: "Corner Crop (Top-Left)",
    },
];
pub(super) const PIN_MIDCLICK_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "reset_scale", label_key: "", fallback_zh: "恢复 100% 原始尺寸", fallback_en: "Reset 100%" },
    ChoiceOption { value: "close", label_key: "", fallback_zh: "关闭贴图", fallback_en: "Close Pin" },
    ChoiceOption { value: "fold", label_key: "", fallback_zh: "折叠缩略", fallback_en: "Fold" },
];
pub(super) const REGION_KEY_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "R", label_key: "", fallback_zh: "R 键", fallback_en: "R" },
    ChoiceOption { value: "`", label_key: "", fallback_zh: "` 反引号", fallback_en: "`" },
    ChoiceOption { value: "F2", label_key: "", fallback_zh: "F2", fallback_en: "F2" },
    ChoiceOption { value: "F4", label_key: "", fallback_zh: "F4", fallback_en: "F4" },
    ChoiceOption { value: "", label_key: "", fallback_zh: "禁用", fallback_en: "Disabled" },
];
pub(super) const REC_FORMAT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "mp4_h264", label_key: "", fallback_zh: "MP4 (H.264)", fallback_en: "MP4 (H.264)" },
    ChoiceOption { value: "mp4_h265", label_key: "", fallback_zh: "MP4 (H.265)", fallback_en: "MP4 (H.265)" },
    ChoiceOption { value: "gif", label_key: "", fallback_zh: "GIF 动图", fallback_en: "GIF" },
    ChoiceOption { value: "webm_vp9", label_key: "", fallback_zh: "WebM (VP9)", fallback_en: "WebM (VP9)" },
];
/// 后端 recording.updateSettings 严格限定 0 | 3 | 5 | 10（整型序列化）
pub(super) const REC_COUNTDOWN_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "不倒计时", fallback_en: "None" },
    ChoiceOption { value: "3", label_key: "", fallback_zh: "3 秒", fallback_en: "3s" },
    ChoiceOption { value: "5", label_key: "", fallback_zh: "5 秒", fallback_en: "5s" },
    ChoiceOption { value: "10", label_key: "", fallback_zh: "10 秒", fallback_en: "10s" },
];
/// 后端 recording.updateSettings 整型序列化：0 无限循环 / -1 仅播一次
pub(super) const GIF_LOOP_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "无限循环播放", fallback_en: "Loop Forever" },
    ChoiceOption { value: "-1", label_key: "", fallback_zh: "仅播放一次", fallback_en: "Play Once" },
];
/// 后端 recording.updateSettings 整型序列化：1=2D / 2=3D
pub(super) const STUDIO_ZOOM_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "1", label_key: "", fallback_zh: "2D 电影平滑推进", fallback_en: "2D Smooth" },
    ChoiceOption { value: "2", label_key: "", fallback_zh: "3D 透视景深运镜", fallback_en: "3D Perspective" },
];
/// 对齐 WatermarkRenderer.h WatermarkMode 整型枚举：0=图片 / 1=角落文字 / 2=全图平铺
pub(super) const WATERMARK_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "品牌图片水印", fallback_en: "Logo Image" },
    ChoiceOption { value: "1", label_key: "", fallback_zh: "角落文字署名", fallback_en: "Corner Text" },
    ChoiceOption { value: "2", label_key: "", fallback_zh: "全图平铺防盗", fallback_en: "Tiled" },
];
/// 对齐 WatermarkRenderer.h WatermarkAnchor（截图水印 0..=4，视频水印 0..=5）
pub(super) const WATERMARK_CAP_ANCHOR_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "左上角", fallback_en: "Top-Left" },
    ChoiceOption { value: "1", label_key: "", fallback_zh: "右上角", fallback_en: "Top-Right" },
    ChoiceOption { value: "2", label_key: "", fallback_zh: "左下角", fallback_en: "Bottom-Left" },
    ChoiceOption { value: "3", label_key: "", fallback_zh: "右下角", fallback_en: "Bottom-Right" },
    ChoiceOption { value: "4", label_key: "", fallback_zh: "画布正中", fallback_en: "Center" },
];
pub(super) const WATERMARK_ANCHOR_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "左上角", fallback_en: "Top-Left" },
    ChoiceOption { value: "1", label_key: "", fallback_zh: "右上角", fallback_en: "Top-Right" },
    ChoiceOption { value: "2", label_key: "", fallback_zh: "左下角", fallback_en: "Bottom-Left" },
    ChoiceOption { value: "3", label_key: "", fallback_zh: "右下角", fallback_en: "Bottom-Right" },
    ChoiceOption { value: "4", label_key: "", fallback_zh: "画布正中", fallback_en: "Center" },
    ChoiceOption { value: "5", label_key: "", fallback_zh: "舞台自由定位", fallback_en: "Custom Position" },
];
/// 对齐 OcrEngine.cpp scriptMode 语种扩展包路由
pub(super) const OCR_SCRIPT_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "中英日默认核心模型", fallback_en: "CJK / Latin Core" },
    ChoiceOption { value: "korean", label_key: "", fallback_zh: "韩语优先 (Korean)", fallback_en: "Korean" },
    ChoiceOption { value: "cyrillic", label_key: "", fallback_zh: "俄语 / 西里尔文 (Cyrillic)", fallback_en: "Cyrillic" },
    ChoiceOption { value: "arabic", label_key: "", fallback_zh: "阿拉伯语 (Arabic)", fallback_en: "Arabic" },
    ChoiceOption { value: "thai", label_key: "", fallback_zh: "泰语 (Thai)", fallback_en: "Thai" },
];
/// 对齐 BeautyShell.h 留白档位: -1 (自动) | 4/6 (细线) | 12 | 20 | 24 | 32 | 48 | 64
pub(super) const BEAUTY_PAD_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "-1", label_key: "", fallback_zh: "智能自动留白", fallback_en: "Auto" },
    ChoiceOption { value: "4", label_key: "", fallback_zh: "4 px", fallback_en: "4 px" },
    ChoiceOption { value: "6", label_key: "", fallback_zh: "6 px", fallback_en: "6 px" },
    ChoiceOption { value: "12", label_key: "", fallback_zh: "12 px", fallback_en: "12 px" },
    ChoiceOption { value: "20", label_key: "", fallback_zh: "20 px", fallback_en: "20 px" },
    ChoiceOption { value: "24", label_key: "", fallback_zh: "24 px", fallback_en: "24 px" },
    ChoiceOption { value: "32", label_key: "", fallback_zh: "32 px", fallback_en: "32 px" },
    ChoiceOption { value: "48", label_key: "", fallback_zh: "48 px", fallback_en: "48 px" },
    ChoiceOption { value: "64", label_key: "", fallback_zh: "64 px", fallback_en: "64 px" },
];
/// 对齐 SpotlightPage.tsx holdDurationMs 常用档位
pub(super) const SPOT_HOLD_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "常亮", fallback_en: "Manual" },
    ChoiceOption { value: "800", label_key: "", fallback_zh: "0.8 秒", fallback_en: "0.8 s" },
    ChoiceOption { value: "1500", label_key: "", fallback_zh: "1.5 秒", fallback_en: "1.5 s" },
    ChoiceOption { value: "3000", label_key: "", fallback_zh: "3.0 秒", fallback_en: "3.0 s" },
    ChoiceOption { value: "5000", label_key: "", fallback_zh: "5.0 秒", fallback_en: "5.0 s" },
];
pub(super) const OCR_ENGINE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "自动 (PP-OCRv6)", fallback_en: "Auto (PP-OCRv6)" },
    ChoiceOption { value: "ppocr_v4", label_key: "", fallback_zh: "离线 PP-OCR", fallback_en: "Offline PP-OCR" },
    ChoiceOption { value: "windows", label_key: "", fallback_zh: "Windows OCR", fallback_en: "Windows OCR" },
];
pub(super) const OCR_COMPUTE_BACKEND_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "自动择优（推荐）", fallback_en: "Auto (Recommended)" },
    ChoiceOption { value: "gpu", label_key: "", fallback_zh: "优先显卡加速", fallback_en: "Prefer GPU" },
    ChoiceOption { value: "cpu", label_key: "", fallback_zh: "纯 CPU 稳态", fallback_en: "CPU Only" },
];
pub(super) const OCR_WORKER_IDLE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "-1", label_key: "", fallback_zh: "自动适配（90 秒~5 分钟）", fallback_en: "Auto Adaptive (90s-5m)" },
    ChoiceOption { value: "5", label_key: "", fallback_zh: "5 分钟", fallback_en: "5 min" },
    ChoiceOption { value: "15", label_key: "", fallback_zh: "15 分钟", fallback_en: "15 min" },
    ChoiceOption { value: "30", label_key: "", fallback_zh: "30 分钟", fallback_en: "30 min" },
    ChoiceOption { value: "60", label_key: "", fallback_zh: "60 分钟", fallback_en: "60 min" },
    ChoiceOption { value: "0", label_key: "", fallback_zh: "本次会话常驻", fallback_en: "Keep Warm for Session" },
];
pub(super) const ZH_CONVERT_PROFILE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "standard", label_key: "", fallback_zh: "通用标准繁简", fallback_en: "Standard Simplified / Traditional" },
    ChoiceOption { value: "tw", label_key: "", fallback_zh: "台湾正体字形", fallback_en: "Taiwan Standard" },
    ChoiceOption { value: "tw_phrases", label_key: "", fallback_zh: "台湾正体与惯用词", fallback_en: "Taiwan + Regional Phrases" },
    ChoiceOption { value: "hk", label_key: "", fallback_zh: "香港繁体字形", fallback_en: "Hong Kong Standard" },
];
pub(super) const OCR_WIN_LANG_CHOICES: &[ChoiceOption] = &[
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
pub(super) const OCR_PRES_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "workbench", label_key: "", fallback_zh: "工作台窗口", fallback_en: "Workbench" },
    ChoiceOption { value: "ephemeral", label_key: "", fallback_zh: "轻盈悬浮窗", fallback_en: "Floating Card" },
    ChoiceOption { value: "pin", label_key: "", fallback_zh: "贴图原位选字", fallback_en: "Pin Live Text" },
    ChoiceOption { value: "silent_copy", label_key: "", fallback_zh: "静默直写剪贴板", fallback_en: "Silent Copy" },
];
pub(super) const OCR_INPLACE_STYLE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "overlay", label_key: "", fallback_zh: "原图叠加层", fallback_en: "Overlay on Original" },
    ChoiceOption { value: "clean", label_key: "", fallback_zh: "纯净重排画布", fallback_en: "Clean Canvas" },
];
pub(super) const OCR_RESULT_PLACEMENT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "remember", label_key: "", fallback_zh: "记住上次位置（首次居中）", fallback_en: "Remember Last Position (Center First)" },
    ChoiceOption { value: "center", label_key: "", fallback_zh: "始终屏幕正中", fallback_en: "Always Center on Screen" },
    ChoiceOption { value: "near_anchor", label_key: "", fallback_zh: "跟随选区就近展开", fallback_en: "Near Selection" },
];
pub(super) const TR_PRES_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "ephemeral", label_key: "", fallback_zh: "轻盈悬浮译文窗", fallback_en: "Floating Popup" },
    ChoiceOption { value: "workbench", label_key: "", fallback_zh: "双语对照工作台", fallback_en: "Workbench" },
    ChoiceOption { value: "pin", label_key: "", fallback_zh: "贴图原位覆盖译图", fallback_en: "In-Place Pin" },
];
pub(super) const TR_PROVIDER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "free_auto", label_key: "", fallback_zh: "免费聚合双源", fallback_en: "Auto Free" },
    ChoiceOption { value: "openai", label_key: "", fallback_zh: "AI 大模型 (OpenAI 兼容)", fallback_en: "OpenAI Compatible" },
    ChoiceOption { value: "deepl", label_key: "", fallback_zh: "DeepL 专业接口", fallback_en: "DeepL" },
    ChoiceOption { value: "claude", label_key: "", fallback_zh: "Anthropic Claude", fallback_en: "Anthropic Claude" },
];
pub(super) const TR_PROMPT_PRESET_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "accurate", label_key: "", fallback_zh: "精准忠实", fallback_en: "Accurate" },
    ChoiceOption { value: "academic", label_key: "", fallback_zh: "学术论文", fallback_en: "Academic" },
    ChoiceOption { value: "natural", label_key: "", fallback_zh: "自然口语", fallback_en: "Natural" },
    ChoiceOption { value: "code", label_key: "", fallback_zh: "代码技术", fallback_en: "Code & Tech" },
    ChoiceOption { value: "polish", label_key: "", fallback_zh: "润色改写", fallback_en: "Polish" },
    ChoiceOption { value: "custom", label_key: "", fallback_zh: "自定义提示词", fallback_en: "Custom" },
];
/// 对齐 src/capture/PluginEntry.cpp langToUi 真实输出值：zh-Hans / zh-Hant + 主流语种
pub(super) const TR_LANG_CHOICES: &[ChoiceOption] = &[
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
pub(super) const OCR_TIER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "mobile", label_key: "", fallback_zh: "轻量极速 (Mobile)", fallback_en: "Mobile Fast" },
    ChoiceOption { value: "server", label_key: "", fallback_zh: "服务端高精度 (Server)", fallback_en: "Server High-Accuracy" },
];
pub(super) const OCR_LINE_BREAK_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "preserve", label_key: "", fallback_zh: "保留原行换行", fallback_en: "Preserve Line Breaks" },
    ChoiceOption { value: "smart_merge", label_key: "", fallback_zh: "智能段落合并", fallback_en: "Smart Paragraph Merge" },
    ChoiceOption { value: "single_line", label_key: "", fallback_zh: "合并为单行", fallback_en: "Merge to Single Line" },
];
pub(super) const CLIP_DENSITY_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "comfortable", label_key: "", fallback_zh: "宽松卡片", fallback_en: "Comfortable Cards" },
    ChoiceOption { value: "standard", label_key: "", fallback_zh: "标准双行", fallback_en: "Standard Rows" },
    ChoiceOption { value: "compact", label_key: "", fallback_zh: "紧凑单行", fallback_en: "Compact Single-Line" },
];
pub(super) const CLIP_HOVER_PREVIEW_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "single_only", label_key: "", fallback_zh: "仅单栏 / 极简模式（推荐）", fallback_en: "Single-Column / Minimal Only (Recommended)" },
    ChoiceOption { value: "always", label_key: "", fallback_zh: "始终开启", fallback_en: "Always On" },
    ChoiceOption { value: "off", label_key: "", fallback_zh: "关闭", fallback_en: "Off" },
];
pub(super) const CLIP_POS_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "follow_mouse", label_key: "", fallback_zh: "跟随光标", fallback_en: "Follow Mouse" },
    ChoiceOption { value: "center", label_key: "clipboard.modeCenter", fallback_zh: "屏幕居中", fallback_en: "Center" },
    ChoiceOption { value: "remember_last", label_key: "", fallback_zh: "记住上次位置", fallback_en: "Remember Last" },
    ChoiceOption { value: "fixed", label_key: "", fallback_zh: "固定坐标", fallback_en: "Fixed" },
];
pub(super) const INJECTED_MOUSE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "自动（兼容 VM/RDP）", fallback_en: "Auto (VM/RDP)" },
    ChoiceOption { value: "always", label_key: "", fallback_zh: "始终接受", fallback_en: "Always Accept" },
    ChoiceOption { value: "off", label_key: "", fallback_zh: "严格忽略", fallback_en: "Strictly Ignore" },
];
pub(super) const GESTURE_TARGET_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "underPointer", label_key: "", fallback_zh: "光标下方窗口", fallback_en: "Under Pointer" },
    ChoiceOption { value: "foreground", label_key: "", fallback_zh: "当前活动前台窗口", fallback_en: "Foreground Window" },
];
pub(super) const GESTURE_TRAIL_COLOR_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "auto", label_key: "", fallback_zh: "自适应高对比", fallback_en: "Auto Contrast" },
    ChoiceOption { value: "custom", label_key: "", fallback_zh: "自定义固定颜色", fallback_en: "Custom Color" },
];
/// 后端 gesture.updateSettings 浮点字段：0 | 1.5 | 2.5 | 4
pub(super) const GESTURE_OUTLINE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "无描边 (0 px)", fallback_en: "None (0 px)" },
    ChoiceOption { value: "1.5", label_key: "", fallback_zh: "精致微描边 (1.5 px)", fallback_en: "Fine (1.5 px)" },
    ChoiceOption { value: "2.5", label_key: "", fallback_zh: "标准清晰描边 (2.5 px)", fallback_en: "Medium (2.5 px)" },
    ChoiceOption { value: "4", label_key: "", fallback_zh: "醒目粗描边 (4 px)", fallback_en: "Bold (4 px)" },
];
/// 后端 gesture.updateSettings 枚举：动作浮标停靠位置（短标签确保居右 Segmented Control）
pub(super) const GESTURE_HUD_POS_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "bottom", label_key: "", fallback_zh: "底部经典", fallback_en: "Bottom" },
    ChoiceOption { value: "center", label_key: "", fallback_zh: "屏幕居中", fallback_en: "Center" },
    ChoiceOption { value: "cursor", label_key: "", fallback_zh: "跟随光标", fallback_en: "Near Cursor" },
];
/// 后端 gesture.updateSettings 枚举：按住修饰键临时放行单次手势（短标签确保居右 Segmented Control）
pub(super) const GESTURE_BYPASS_MOD_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "none", label_key: "", fallback_zh: "关闭", fallback_en: "Off" },
    ChoiceOption { value: "alt", label_key: "", fallback_zh: "Alt", fallback_en: "Alt" },
    ChoiceOption { value: "shift", label_key: "", fallback_zh: "Shift", fallback_en: "Shift" },
    ChoiceOption { value: "ctrl", label_key: "", fallback_zh: "Ctrl", fallback_en: "Ctrl" },
];
/// 后端 gesture.updateSettings 枚举：关闭标签页手势 (Ctrl+W / CloseTab) 策略 (Issue #435)
pub(super) const GESTURE_CLOSE_TAB_POLICY_CHOICES: &[ChoiceOption] = &[
    ChoiceOption {
        value: "passthrough",
        label_key: "gesture.closeTabPolicyPassthrough",
        fallback_zh: "仅关闭标签页 (Ctrl+W)",
        fallback_en: "Close Tab Only (Ctrl+W)",
    },
    ChoiceOption {
        value: "smart_close",
        label_key: "gesture.closeTabPolicySmartClose",
        fallback_zh: "智能关闭 (非多标签直关窗口)",
        fallback_en: "Smart Close (Close Non-Tabbed)",
    },
];
/// 后端 gesture.updateSettings 整型字段：0 | 300 | 500 | 800 | 1200 | 2000
pub(super) const GESTURE_INIT_TIMEOUT_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "0", label_key: "", fallback_zh: "不限时", fallback_en: "Off" },
    ChoiceOption { value: "300", label_key: "", fallback_zh: "300 ms", fallback_en: "300 ms" },
    ChoiceOption { value: "500", label_key: "", fallback_zh: "500 ms", fallback_en: "500 ms" },
    ChoiceOption { value: "800", label_key: "", fallback_zh: "800 ms", fallback_en: "800 ms" },
    ChoiceOption { value: "1200", label_key: "", fallback_zh: "1200 ms", fallback_en: "1200 ms" },
    ChoiceOption { value: "2000", label_key: "", fallback_zh: "2000 ms", fallback_en: "2000 ms" },
];
pub(super) const WEB_SEARCH_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "bing", label_key: "", fallback_zh: "Bing 必应", fallback_en: "Bing" },
    ChoiceOption { value: "google", label_key: "", fallback_zh: "Google", fallback_en: "Google" },
    ChoiceOption { value: "baidu", label_key: "", fallback_zh: "百度", fallback_en: "Baidu" },
    ChoiceOption { value: "duckduckgo", label_key: "", fallback_zh: "DuckDuckGo", fallback_en: "DuckDuckGo" },
];
pub(super) const SNAP_TRIGGER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "shift", label_key: "", fallback_zh: "按住 Shift 拖窗", fallback_en: "Hold Shift" },
    ChoiceOption { value: "right_click", label_key: "", fallback_zh: "拖窗时点击右键", fallback_en: "Right-Click Drag" },
    ChoiceOption { value: "edge", label_key: "", fallback_zh: "拖至屏幕边缘自动激活", fallback_en: "Screen Edge" },
    ChoiceOption {
        value: "always",
        label_key: "windowManager.snapTriggerAlways",
        fallback_zh: "直接拖窗自动显示",
        fallback_en: "Always on Drag",
    },
];
/// 对齐 Rust window_kit UnrelatedWindowAction: keep | minimize | minimize_to_tray
pub(super) const WS_UNRELATED_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "keep", label_key: "", fallback_zh: "保留原状", fallback_en: "Keep" },
    ChoiceOption { value: "minimize", label_key: "", fallback_zh: "最小化到任务栏", fallback_en: "Minimize" },
    ChoiceOption { value: "minimize_to_tray", label_key: "", fallback_zh: "收纳到系统托盘", fallback_en: "Minimize to Tray" },
];
pub(super) const QS_DENSITY_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "compact", label_key: "", fallback_zh: "紧凑", fallback_en: "Compact" },
    ChoiceOption { value: "comfortable", label_key: "", fallback_zh: "舒展", fallback_en: "Comfortable" },
];
pub(super) const ALTDRAG_MOD_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "alt", label_key: "", fallback_zh: "Alt + 鼠标拖拽", fallback_en: "Alt + Drag" },
    ChoiceOption { value: "ctrl_alt", label_key: "", fallback_zh: "Ctrl + Alt + 拖拽", fallback_en: "Ctrl+Alt + Drag" },
];
pub(super) const SEARCH_CAT_CHOICES: &[ChoiceOption] = &[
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
pub(super) const SEARCH_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "name", label_key: "", fallback_zh: "仅文件名", fallback_en: "Filename Only" },
    ChoiceOption { value: "both", label_key: "", fallback_zh: "文件名 + 正文", fallback_en: "Name + Content" },
    ChoiceOption { value: "content", label_key: "", fallback_zh: "仅搜正文", fallback_en: "Content Only" },
];
pub(super) const SEARCH_RANKING_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "balanced_frecency", label_key: "", fallback_zh: "启动器优先", fallback_en: "Launcher First" },
    ChoiceOption { value: "files_first", label_key: "", fallback_zh: "文件优先", fallback_en: "Files First" },
    ChoiceOption { value: "launcher_first", label_key: "", fallback_zh: "书签与开发", fallback_en: "Bookmarks & Dev" },
];
/// 对齐 SearchPlugin.cpp normalizeMemoryModeString: full_resident | idle_trim | idle_stop
pub(super) const SEARCH_MEM_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "full_resident", label_key: "", fallback_zh: "全量常驻", fallback_en: "Full Resident" },
    ChoiceOption { value: "idle_trim", label_key: "", fallback_zh: "闲置收缩", fallback_en: "Idle Trim" },
    ChoiceOption { value: "idle_stop", label_key: "", fallback_zh: "闲置停服", fallback_en: "Idle Stop" },
];
pub(super) const SEARCH_ICON_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "native", label_key: "", fallback_zh: "原生系统图标", fallback_en: "Native Icons" },
    ChoiceOption { value: "vector", label_key: "", fallback_zh: "极简矢量图标", fallback_en: "Vector Icons" },
];
/// 对齐 PathMemoryManager.cpp sanitizeRibbonPosition
pub(super) const DIALOG_RIBBON_POS_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "top-right", label_key: "", fallback_zh: "顶部靠右", fallback_en: "Top-Right" },
    ChoiceOption { value: "top-center", label_key: "", fallback_zh: "顶部居中", fallback_en: "Top-Center" },
    ChoiceOption { value: "bottom-right", label_key: "", fallback_zh: "底部靠右", fallback_en: "Bottom-Right" },
    ChoiceOption { value: "bottom-center", label_key: "", fallback_zh: "底部居中", fallback_en: "Bottom-Center" },
];
/// 对齐 MessageBridge.cpp normalizePicasaDefaultZoomMode（8 档）
pub(super) const PICASA_ZOOM_CHOICES: &[ChoiceOption] = &[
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
pub(super) const PICASA_WIN_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "overlay", label_key: "", fallback_zh: "经典浮动悬浮层", fallback_en: "Floating Overlay" },
    ChoiceOption { value: "windowed", label_key: "", fallback_zh: "独立标准窗口", fallback_en: "Standalone Window" },
];
pub(super) const KEYCAST_FILTER_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "smart_shortcuts", label_key: "", fallback_zh: "仅组合快捷键", fallback_en: "Smart Shortcuts" },
    ChoiceOption { value: "with_single_modifiers", label_key: "", fallback_zh: "快捷键 + 单修饰键", fallback_en: "+ Single Modifiers" },
    ChoiceOption { value: "all_keys", label_key: "", fallback_zh: "显示全部按键", fallback_en: "All Keys" },
];
pub(super) const KEYCAST_ANIM_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "slide", label_key: "", fallback_zh: "阻尼滑入 (Slide)", fallback_en: "Slide" },
    ChoiceOption { value: "pop", label_key: "", fallback_zh: "气泡弹出 (Pop)", fallback_en: "Pop" },
    ChoiceOption { value: "fade", label_key: "", fallback_zh: "柔和渐现 (Fade)", fallback_en: "Fade" },
    ChoiceOption { value: "none", label_key: "", fallback_zh: "无动效", fallback_en: "None" },
];
pub(super) const SPOT_TRAIL_COLOR_MODE_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "rainbow", label_key: "", fallback_zh: "幻彩光谱流转", fallback_en: "Rainbow Spectrum" },
    ChoiceOption { value: "accent", label_key: "", fallback_zh: "跟随主题强调色", fallback_en: "Brand Accent" },
];

