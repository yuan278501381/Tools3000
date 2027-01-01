//! 贴图 16 语种微晶右键菜单纯数据模型与布局引擎 (`pin_window_native/context_menu_model.rs`)。
//!
//! 1:1 复刻 `main:src/capture/PinContextMenuModel.cpp`：
//! - 校准 6 格快捷栏（复制 / 标注 / 识字 / 旋转[Shift逆旋] / 反色[激活态] / 保存）；
//! - 彻底消除 `L` 快捷键冲突：`ToggleLock` 不标冲突的 `L`，逆时针旋转 90° 标 `L`，穿透标 `T`，置顶标 `P`；
//! - 补齐「合并全部贴图为拼图 (`MergeAllPinsToCollage`)」、边框 4 风格子菜单、源语 (`OcrScript`) 与目标语 (`TranslateTarget`) 子菜单、禁用态与分组计数；
//! - 零 HWND 副作用，支持确定性单元测试。

use t3k_capture_pin::{GROUP_PALETTE_HEXES, PinBorderStyle, PinDoubleClickAction};
use t3k_graphics::{ColorF, RectF, VectorIconId, parse_hex_color};

use crate::capture::pin_windows::{PinHostInstance, PinSubmenuKind};
use crate::overlay_i18n::OverlayI18n;

pub(crate) const HEADER_H_DIP: f32 = 50.0;
pub(crate) const SLIDER_H_DIP: f32 = 36.0;
pub(crate) const ITEM_H_DIP: f32 = 32.0;
pub(crate) const SEP_H_DIP: f32 = 9.0;
pub(crate) const PAD_X_DIP: f32 = 8.0;
pub(crate) const PAD_Y_DIP: f32 = 8.0;
pub(crate) const ROOT_W_DIP: f32 = 318.0;
pub(crate) const SUB_W_DIP: f32 = 256.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MenuActionKind {
    Separator,
    CopySelectedText,
    ToggleGifPlayback,
    EditNote,
    ToggleAlwaysOnTop,
    ToggleLock,
    ToggleClickThrough,
    ToggleFold,
    OpenSubmenu(PinSubmenuKind),
    // 文字识字与翻译
    TranslateInPlace,
    RetranslateInPlace,
    ExtractText,
    ToggleTranslationOverlay,
    CopyTranslatedText,
    SelectAllText,
    CopyAllText,
    StartTextReplace,
    OpenOcrScriptPicker,
    OpenTranslateTargetPicker,
    OpenTranslateSettings,
    OpenPinSettings,
    SetOcrScript(usize),
    SetTranslateTarget(usize),
    // 局部裁剪、取色、旋转翻转与滤镜
    StartCropMode,
    PickPixelColor,
    RotateCw,
    RotateCcw,
    FlipH,
    FlipV,
    Grayscale,
    Invert,
    ResetScale,
    FitScreen,
    SetBorderStyle(PinBorderStyle),
    ToggleBorderlessPure,
    // 分组治理（1..=9 组、重命名、换组色、重置元数据）
    GroupAssign(i32),
    GroupNew,
    GroupRemove,
    GroupAutoUngrouped,
    GroupViewAll,
    GroupViewOnly(i32),
    GroupArrangeCurrent(i32),
    GroupRenameCurrent(i32),
    GroupSetColorPreset(i32, usize),
    GroupResetMeta(i32),
    GroupDissolveCurrent(i32),
    GroupCloseCurrent(i32),
    // 多贴图批量管理
    ArrangeAll,
    MergeAllPinsToCollage,
    UndoClosePin,
    ToggleHideAll,
    CloseOthers,
    CloseAll,
    // 杂项与关闭
    SaveImage,
    CopyImage,
    ClosePin,
    SetDblClick(PinDoubleClickAction),
}

pub(crate) const OCR_SCRIPT_OPTIONS: &[(&str, &str, &str)] = &[
    ("auto", "自动识别语言", "Auto Detect"),
    ("zh_en", "中文 / 英文混排", "Chinese & English"),
    ("zh-CN", "简体中文", "Simplified Chinese"),
    ("zh-TW", "繁体中文", "Traditional Chinese"),
    ("en", "英文 (English)", "English"),
    ("ja", "日语 (日本語)", "Japanese"),
    ("ko", "韩语 (한국어)", "Korean"),
];

pub(crate) const TRANSLATE_TARGET_OPTIONS: &[(&str, &str, &str)] = &[
    ("auto", "自动 (跟随界面)", "Auto (UI Language)"),
    ("zh-CN", "简体中文", "Simplified Chinese"),
    ("zh-TW", "繁体中文", "Traditional Chinese"),
    ("en-US", "英语 (English)", "English"),
    ("ja-JP", "日语 (日本語)", "Japanese"),
    ("ko-KR", "韩语 (한국어)", "Korean"),
    ("de-DE", "德语 (Deutsch)", "German"),
    ("fr-FR", "法语 (Français)", "French"),
    ("es-ES", "西班牙语 (Español)", "Spanish"),
    ("ru-RU", "俄语 (Русский)", "Russian"),
    ("ar-SA", "阿拉伯语 (العربية)", "Arabic"),
];

#[derive(Clone, Debug)]
pub(crate) struct MenuRow {
    pub action: MenuActionKind,
    pub icon: Option<VectorIconId>,
    pub dot_color: Option<ColorF>,
    pub label: String,
    pub shortcut: String,
    pub checked: bool,
    pub disabled: bool,
    pub danger: bool,
    pub has_submenu: bool,
}

#[derive(Clone)]
pub(crate) struct MenuLayoutMetrics {
    pub win_w: i32,
    pub win_h: i32,
    pub header_rects: [RectF; 6],
    pub slider_track_rect: RectF,
    pub slider_row_rect: RectF,
    pub row_rects: Vec<(RectF, MenuRow)>,
}

pub(crate) const GROUP_COLOR_PRESET_NAMES: &[(&str, &str)] = &[
    ("天空蓝", "Sky Blue"),
    ("翡翠绿", "Emerald"),
    ("琥珀金", "Amber"),
    ("玫瑰红", "Rose"),
    ("紫罗兰", "Violet"),
    ("青碧色", "Cyan"),
    ("橙珊瑚", "Orange"),
    ("樱花粉", "Pink"),
    ("青柠绿", "Lime"),
    ("靛蓝紫", "Indigo"),
    ("薄荷青", "Teal"),
    ("赤焰红", "Red"),
];

#[derive(Clone, Debug)]
pub(crate) struct MenuPoolMeta {
    pub total_visible_pins: usize,
    pub closed_recycle_count: usize,
    pub all_hidden: bool,
    pub active_group_filter: i32,
    pub group_counts: [usize; 10],
    pub group_custom_names: [Option<String>; 10],
    pub group_accent_hexes: [String; 10],
    pub group_has_customization: [bool; 10],
    pub hide_all_shortcut_text: String,
}

impl MenuPoolMeta {
    pub fn from_counts(counts: [usize; 7]) -> Self {
        let mut counts10 = [0usize; 10];
        counts10[..7].copy_from_slice(&counts);
        let accent_hexes: [String; 10] = std::array::from_fn(|gid| {
            if gid == 0 {
                "#64748B".to_string()
            } else {
                GROUP_PALETTE_HEXES[(gid - 1) % GROUP_PALETTE_HEXES.len()].to_string()
            }
        });
        Self {
            total_visible_pins: counts.iter().sum::<usize>().max(1),
            closed_recycle_count: 0,
            all_hidden: false,
            active_group_filter: -1,
            group_counts: counts10,
            group_custom_names: std::array::from_fn(|_| None),
            group_accent_hexes: accent_hexes,
            group_has_customization: [false; 10],
            hide_all_shortcut_text: "Ctrl+Alt+Shift+H".to_string(),
        }
    }
}

fn sep_row() -> MenuRow {
    MenuRow {
        action: MenuActionKind::Separator,
        icon: None,
        dot_color: None,
        label: String::new(),
        shortcut: String::new(),
        checked: false,
        disabled: false,
        danger: false,
        has_submenu: false,
    }
}

pub(crate) fn build_root_rows_with_meta(inst: &PinHostInstance, meta: &MenuPoolMeta) -> Vec<MenuRow> {
    let i18n = OverlayI18n::global();
    let mut rows = Vec::with_capacity(20);

    // 1. 局部 OCR 选字动态置顶（批注预览态或存在矢量批注时按 Ctrl+C 复制带标注图，不置顶纯文字复制）
    if !inst.ocr_selected_text.is_empty()
        && inst.markup_elements.is_empty()
        && !inst.text_replace_mode
        && !inst.crop_mode
    {
        rows.push(MenuRow {
            action: MenuActionKind::CopySelectedText,
            icon: Some(VectorIconId::ActionCopy),
            dot_color: None,
            label: i18n.tr("复制所选文字", "Copy Selected Text"),
            shortcut: "Ctrl+C".into(),
            checked: false,
            disabled: false,
            danger: false,
            has_submenu: false,
        });
        rows.push(sep_row());
    }

    // 2. 动图播放控制（仅多帧 GIF 显示）
    if inst.is_animated_gif() {
        let playing = inst.is_gif_playing();
        rows.push(MenuRow {
            action: MenuActionKind::ToggleGifPlayback,
            icon: Some(if playing {
                VectorIconId::ActionRecordPause
            } else {
                VectorIconId::ActionRecordStart
            }),
            dot_color: None,
            label: if playing {
                i18n.tr("暂停动图播放", "Pause Animation")
            } else {
                i18n.tr("继续动图播放", "Resume Animation")
            },
            shortcut: "Space".into(),
            checked: playing,
            disabled: false,
            danger: false,
            has_submenu: false,
        });
    }

    // 3. 核心状态直达项（严格对齐 main:PinContextMenuModel.cpp 与 PinInputController.cpp）
    rows.push(MenuRow {
        action: MenuActionKind::EditNote,
        icon: Some(VectorIconId::ActionNote),
        dot_color: None,
        label: if inst.note_caption.caption.trim().is_empty() {
            i18n.tr("添加备注...", "Add Note...")
        } else {
            i18n.tr("编辑备注...", "Edit Note...")
        },
        shortcut: "F2".into(),
        checked: !inst.note_caption.caption.trim().is_empty(),
        disabled: false,
        danger: false,
        has_submenu: false,
    });
    rows.push(MenuRow {
        action: MenuActionKind::ToggleFold,
        icon: Some(VectorIconId::ActionFold),
        dot_color: None,
        label: if inst.collapsed {
            i18n.tr("展开迷你贴图", "Expand Pin")
        } else {
            i18n.tr("折叠为迷你条", "Collapse to Bar")
        },
        shortcut: "M".into(),
        checked: inst.collapsed,
        disabled: false,
        danger: false,
        has_submenu: false,
    });
    rows.push(MenuRow {
        action: MenuActionKind::ToggleClickThrough,
        icon: Some(VectorIconId::ActionClickThrough),
        dot_color: None,
        label: i18n.tr("鼠标穿透 (幽灵模式)", "Click-Through (Ghost)"),
        shortcut: "T".into(),
        checked: inst.click_through,
        disabled: false,
        danger: false,
        has_submenu: false,
    });
    rows.push(MenuRow {
        action: MenuActionKind::ToggleAlwaysOnTop,
        icon: Some(VectorIconId::ActionPin),
        dot_color: None,
        label: i18n.tr("始终置顶", "Always on Top"),
        shortcut: "P".into(),
        checked: inst.always_on_top,
        disabled: false,
        danger: false,
        has_submenu: false,
    });
    // 严守快捷键一致性：L 归属「逆时针旋转 90°」，锁定位置与缩放不标冲突的 L！
    rows.push(MenuRow {
        action: MenuActionKind::ToggleLock,
        icon: Some(VectorIconId::ActionLock),
        dot_color: None,
        label: i18n.tr("锁定位置与缩放", "Lock Position & Zoom"),
        shortcut: String::new(),
        checked: inst.locked,
        disabled: false,
        danger: false,
        has_submenu: false,
    });

    rows.push(sep_row());

    // 4. 二级聚合子菜单
    if !inst.collapsed && inst.crop_mode {
        rows.push(MenuRow {
            action: MenuActionKind::StartCropMode,
            icon: Some(VectorIconId::PropSpotlightBorder),
            dot_color: None,
            label: i18n.tr("退出局部裁剪", "Exit Crop Mode"),
            shortcut: "K".into(),
            checked: true,
            disabled: false,
            danger: false,
            has_submenu: false,
        });
    }
    rows.push(MenuRow {
        action: MenuActionKind::OpenSubmenu(PinSubmenuKind::OcrAndTranslate),
        icon: Some(VectorIconId::ActionTranslate),
        dot_color: None,
        label: i18n.tr("文字划选与翻译", "OCR & Translate"),
        shortcut: String::new(),
        checked: inst.ocr_selection_mode || inst.translate_bar.visible,
        disabled: false,
        danger: false,
        has_submenu: true,
    });
    rows.push(MenuRow {
        action: MenuActionKind::OpenSubmenu(PinSubmenuKind::Transform),
        icon: Some(VectorIconId::ActionRotateCw),
        dot_color: None,
        label: i18n.tr("旋转翻转与滤镜", "Transform & Filters"),
        shortcut: String::new(),
        checked: false,
        disabled: false,
        danger: false,
        has_submenu: true,
    });
    rows.push(MenuRow {
        action: MenuActionKind::OpenSubmenu(PinSubmenuKind::BorderStyle),
        icon: Some(VectorIconId::PropSpotlightBorder),
        dot_color: None,
        label: i18n.tr("贴图边框风格", "Border Style"),
        shortcut: String::new(),
        checked: false,
        disabled: false,
        danger: false,
        has_submenu: true,
    });

    let cur_gid = inst.group_id.parse::<usize>().unwrap_or(0);
    let mut group_row = MenuRow {
        action: MenuActionKind::OpenSubmenu(PinSubmenuKind::Group),
        icon: Some(VectorIconId::ActionPinGroup),
        dot_color: None,
        label: i18n.tr("贴图分组", "Pin Group"),
        shortcut: String::new(),
        checked: false,
        disabled: false,
        danger: false,
        has_submenu: true,
    };
    if (1..=9).contains(&cur_gid) {
        group_row.dot_color = parse_hex_color(&meta.group_accent_hexes[cur_gid])
            .or_else(|| parse_hex_color(GROUP_PALETTE_HEXES[cur_gid - 1]));
        let cnt = meta.group_counts[cur_gid];
        if cnt > 0 {
            group_row.shortcut = format!("{cnt}");
        }
    } else if (1..=12).contains(&cur_gid) {
        group_row.dot_color = parse_hex_color(GROUP_PALETTE_HEXES[cur_gid - 1]);
    }
    rows.push(group_row);

    rows.push(MenuRow {
        action: MenuActionKind::OpenSubmenu(PinSubmenuKind::MultiPin),
        icon: Some(VectorIconId::ActionArrangeGrid),
        dot_color: None,
        label: i18n.tr("多贴图批量管理", "Manage All Pins"),
        shortcut: format!("{}", meta.total_visible_pins),
        checked: false,
        disabled: false,
        danger: false,
        has_submenu: true,
    });

    rows.push(sep_row());

    // 5. 底部干净单张关闭出口
    rows.push(MenuRow {
        action: MenuActionKind::ClosePin,
        icon: Some(VectorIconId::ActionClose),
        dot_color: None,
        label: i18n.tr("关闭贴图", "Close Pin"),
        shortcut: "Esc".into(),
        checked: false,
        disabled: false,
        danger: true,
        has_submenu: false,
    });

    rows
}

pub(crate) fn build_submenu_rows_with_meta(
    inst: &PinHostInstance,
    kind: PinSubmenuKind,
    meta: &MenuPoolMeta,
) -> Vec<MenuRow> {
    let i18n = OverlayI18n::global();
    match kind {
        PinSubmenuKind::OcrAndTranslate => {
            let cur_script_lbl = OCR_SCRIPT_OPTIONS
                .iter()
                .find(|&&(c, _, _)| c.eq_ignore_ascii_case(&inst.translate_bar.ocr_script_mode))
                .map(|&(_, zh, en)| i18n.tr(zh, en))
                .unwrap_or_else(|| i18n.tr("自动", "Auto"));
            let cur_target_lbl = TRANSLATE_TARGET_OPTIONS
                .iter()
                .find(|&&(c, _, _)| {
                    c.eq_ignore_ascii_case(&inst.translate_bar.target_lang)
                        || (!inst.translate_bar.target_lang.is_empty()
                            && c.starts_with(&inst.translate_bar.target_lang))
                })
                .map(|&(_, zh, en)| i18n.tr(zh, en))
                .unwrap_or_else(|| i18n.tr("自动", "Auto"));
            vec![
                MenuRow {
                    action: MenuActionKind::TranslateInPlace,
                    icon: Some(VectorIconId::ActionTranslate),
                    dot_color: None,
                    label: i18n.tr("原位翻译图片", "Translate Image In-Place"),
                    shortcut: "Ctrl+Shift+T".into(),
                    checked: inst.translate_bar.visible,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                MenuRow {
                    action: MenuActionKind::RetranslateInPlace,
                    icon: Some(VectorIconId::ActionTranslate),
                    dot_color: None,
                    label: i18n.tr("重新翻译", "Retranslate"),
                    shortcut: String::new(),
                    checked: false,
                    disabled: !inst.has_translation_result(),
                    danger: false,
                    has_submenu: false,
                },
                MenuRow {
                    action: MenuActionKind::ExtractText,
                    icon: Some(VectorIconId::ActionExtractText),
                    dot_color: None,
                    label: i18n.tr("提取文字 / 划选模式", "Extract / Select Text"),
                    shortcut: "Ctrl+T".into(),
                    checked: inst.ocr_selection_mode,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                MenuRow {
                    action: MenuActionKind::StartTextReplace,
                    icon: Some(VectorIconId::TextReplaceEdit),
                    dot_color: None,
                    label: i18n.tr("原位无痕改字", "In-Place Text Edit"),
                    shortcut: String::new(),
                    checked: inst.text_replace_mode,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                sep_row(),
                MenuRow {
                    action: MenuActionKind::OpenOcrScriptPicker,
                    icon: Some(VectorIconId::ActionExtractText),
                    dot_color: None,
                    label: i18n.tr_fmt(
                        "识别源语言 ({0})",
                        "OCR Source ({0})",
                        &[&cur_script_lbl],
                    ),
                    shortcut: String::new(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: true,
                },
                MenuRow {
                    action: MenuActionKind::OpenTranslateTargetPicker,
                    icon: Some(VectorIconId::ActionTranslate),
                    dot_color: None,
                    label: i18n.tr_fmt(
                        "翻译目标语言 ({0})",
                        "Target Lang ({0})",
                        &[&cur_target_lbl],
                    ),
                    shortcut: String::new(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: true,
                },
                MenuRow {
                    action: MenuActionKind::OpenTranslateSettings,
                    icon: Some(VectorIconId::ActionPin),
                    dot_color: None,
                    label: i18n.tr("打开翻译设置...", "Open Translation Settings..."),
                    shortcut: String::new(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                sep_row(),
                MenuRow {
                    action: MenuActionKind::ToggleTranslationOverlay,
                    icon: Some(VectorIconId::ActionSwap),
                    dot_color: None,
                    label: i18n.tr("切换原图 / 译图对照", "Toggle Original / Translated"),
                    shortcut: "Tab".into(),
                    checked: inst.translate_bar.showing_translation,
                    disabled: !inst.has_translation_result(),
                    danger: false,
                    has_submenu: false,
                },
                MenuRow {
                    action: MenuActionKind::CopyTranslatedText,
                    icon: Some(VectorIconId::ActionCopy),
                    dot_color: None,
                    label: i18n.tr("复制全部译文", "Copy All Translated Text"),
                    shortcut: String::new(),
                    checked: false,
                    disabled: !inst.has_translation_result(),
                    danger: false,
                    has_submenu: false,
                },
                sep_row(),
                MenuRow {
                    action: MenuActionKind::SelectAllText,
                    icon: Some(VectorIconId::ActionExtractText),
                    dot_color: None,
                    label: i18n.tr("全选贴图文字", "Select All Text"),
                    shortcut: "Ctrl+A".into(),
                    checked: false,
                    disabled: inst.ocr_lines.is_empty(),
                    danger: false,
                    has_submenu: false,
                },
                MenuRow {
                    action: MenuActionKind::CopyAllText,
                    icon: Some(VectorIconId::ActionCopy),
                    dot_color: None,
                    label: i18n.tr("快速复制已识文字", "Quick Copy Recognized Text"),
                    shortcut: "Ctrl+Shift+C".into(),
                    checked: false,
                    disabled: inst.ocr_lines.is_empty() && inst.ocr_selected_text.is_empty(),
                    danger: false,
                    has_submenu: false,
                },
            ]
        }
        PinSubmenuKind::Transform => {
            let mut rows = Vec::with_capacity(14);
            if !inst.collapsed {
                rows.push(MenuRow {
                    action: MenuActionKind::StartCropMode,
                    icon: Some(VectorIconId::PropSpotlightBorder),
                    dot_color: None,
                    label: if inst.crop_mode {
                        i18n.tr("退出局部裁剪", "Exit Crop Mode")
                    } else {
                        i18n.tr("局部裁剪", "Crop Pin")
                    },
                    shortcut: "K".into(),
                    checked: inst.crop_mode,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                });
                rows.push(MenuRow {
                    action: MenuActionKind::PickPixelColor,
                    icon: Some(VectorIconId::ActionCopy),
                    dot_color: None,
                    label: i18n.tr("取此处像素颜色", "Pick Pixel Color"),
                    shortcut: "C".into(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                });
                rows.push(sep_row());
            }
            rows.extend([
                MenuRow {
                    action: MenuActionKind::ResetScale,
                    icon: Some(VectorIconId::ActionResetScale),
                    dot_color: None,
                    label: i18n.tr("1:1 原始尺寸", "1:1 Original Scale"),
                    shortcut: "0".into(),
                    checked: (inst.zoom_scale - 1.0).abs() < 0.015,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                MenuRow {
                    action: MenuActionKind::FitScreen,
                    icon: Some(VectorIconId::ActionArrangeGrid),
                    dot_color: None,
                    label: i18n.tr("适配屏幕", "Fit to Screen"),
                    shortcut: String::new(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                sep_row(),
                MenuRow {
                    action: MenuActionKind::RotateCw,
                    icon: Some(VectorIconId::ActionRotateCw),
                    dot_color: None,
                    label: i18n.tr("顺时针旋转 90°", "Rotate Right 90°"),
                    shortcut: "R".into(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                MenuRow {
                    action: MenuActionKind::RotateCcw,
                    icon: Some(VectorIconId::ActionRotateCcw),
                    dot_color: None,
                    label: i18n.tr("逆时针旋转 90°", "Rotate Left 90°"),
                    shortcut: "L".into(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                MenuRow {
                    action: MenuActionKind::FlipH,
                    icon: Some(VectorIconId::ActionFlipHorizontal),
                    dot_color: None,
                    label: i18n.tr("水平翻转", "Flip Horizontal"),
                    shortcut: "H".into(),
                    checked: inst.flip_h,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                MenuRow {
                    action: MenuActionKind::FlipV,
                    icon: Some(VectorIconId::ActionFlipVertical),
                    dot_color: None,
                    label: i18n.tr("垂直翻转", "Flip Vertical"),
                    shortcut: "V".into(),
                    checked: inst.flip_v,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                sep_row(),
                MenuRow {
                    action: MenuActionKind::Grayscale,
                    icon: Some(VectorIconId::ActionGrayscale),
                    dot_color: None,
                    label: i18n.tr("灰度黑白", "Grayscale"),
                    shortcut: "G".into(),
                    checked: inst.grayscale,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                MenuRow {
                    action: MenuActionKind::Invert,
                    icon: Some(VectorIconId::ActionInvert),
                    dot_color: None,
                    label: i18n.tr("反色", "Invert"),
                    shortcut: "I".into(),
                    checked: inst.inverted,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
                sep_row(),
                MenuRow {
                    action: MenuActionKind::ToggleBorderlessPure,
                    icon: Some(VectorIconId::PropSpotlightBorder),
                    dot_color: None,
                    label: i18n.tr("纯净无边框 (无边无影)", "Pure Borderless"),
                    shortcut: "B".into(),
                    checked: !inst.border_chrome.show_border && !inst.border_chrome.show_shadow,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                },
            ]);
            rows
        }
        PinSubmenuKind::BorderStyle => vec![
            MenuRow {
                action: MenuActionKind::SetBorderStyle(PinBorderStyle::SoftGlow),
                icon: None,
                dot_color: None,
                label: i18n.tr("柔和微光 (默认)", "Soft Glow (Default)"),
                shortcut: String::new(),
                checked: inst.border_chrome.style == PinBorderStyle::SoftGlow,
                disabled: false,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::SetBorderStyle(PinBorderStyle::VividGlow),
                icon: None,
                dot_color: None,
                label: i18n.tr("常驻外发光", "Vivid Glow"),
                shortcut: String::new(),
                checked: inst.border_chrome.style == PinBorderStyle::VividGlow,
                disabled: false,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::SetBorderStyle(PinBorderStyle::ShadowOnly),
                icon: None,
                dot_color: None,
                label: i18n.tr("纯立体柔影", "Shadow Only"),
                shortcut: String::new(),
                checked: inst.border_chrome.style == PinBorderStyle::ShadowOnly,
                disabled: false,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::SetBorderStyle(PinBorderStyle::None),
                icon: None,
                dot_color: None,
                label: i18n.tr("纯净无边框", "No Border"),
                shortcut: "B".into(),
                checked: inst.border_chrome.style == PinBorderStyle::None,
                disabled: false,
                danger: false,
                has_submenu: false,
            },
        ],
        PinSubmenuKind::Group => {
            let mut list = Vec::new();
            let cur_gid = inst.group_id.parse::<i32>().unwrap_or(0);
            for gid in 1..=9i32 {
                let idx = gid as usize;
                let col = parse_hex_color(&meta.group_accent_hexes[idx])
                    .or_else(|| parse_hex_color(GROUP_PALETTE_HEXES[idx - 1]));
                let g_str = gid.to_string();
                let mut lbl = meta.group_custom_names[idx]
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| i18n.tr_fmt("{0}组", "Group {0}", &[&g_str]));
                let cnt = meta.group_counts[idx];
                if cnt > 0 {
                    lbl.push_str(&format!(" ({cnt})"));
                }
                list.push(MenuRow {
                    action: MenuActionKind::GroupAssign(gid),
                    icon: None,
                    dot_color: col,
                    label: lbl,
                    shortcut: format!("Ctrl+{gid}"),
                    checked: cur_gid == gid,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                });
            }
            list.push(sep_row());
            list.push(MenuRow {
                action: MenuActionKind::GroupNew,
                icon: Some(VectorIconId::ActionPinGroup),
                dot_color: None,
                label: i18n.tr("+ 新建分组并归入", "+ New Group & Assign"),
                shortcut: String::new(),
                checked: false,
                disabled: false,
                danger: false,
                has_submenu: false,
            });
            list.push(MenuRow {
                action: MenuActionKind::GroupAutoUngrouped,
                icon: Some(VectorIconId::ActionPinGroup),
                dot_color: None,
                label: i18n.tr("一键编组未分组贴图", "Auto-Group Ungrouped"),
                shortcut: "Ctrl+Shift+G".into(),
                checked: false,
                disabled: false,
                danger: false,
                has_submenu: false,
            });
            if cur_gid > 0 {
                let cur_idx = (cur_gid as usize).min(9);
                list.push(MenuRow {
                    action: MenuActionKind::GroupRemove,
                    icon: Some(VectorIconId::ActionClose),
                    dot_color: None,
                    label: i18n.tr("移出当前分组", "Remove from Group"),
                    shortcut: "Ctrl+0".into(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                });
                list.push(sep_row());
                list.push(MenuRow {
                    action: MenuActionKind::GroupArrangeCurrent(cur_gid),
                    icon: Some(VectorIconId::ActionArrangeGrid),
                    dot_color: None,
                    label: i18n.tr("网格整理本组贴图", "Arrange Group in Grid"),
                    shortcut: String::new(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                });
                list.push(MenuRow {
                    action: MenuActionKind::GroupRenameCurrent(cur_gid),
                    icon: Some(VectorIconId::ActionAnnotator),
                    dot_color: None,
                    label: i18n.tr("重命名本组...", "Rename Group..."),
                    shortcut: String::new(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                });
                list.push(MenuRow {
                    action: MenuActionKind::OpenSubmenu(PinSubmenuKind::GroupColor),
                    icon: None,
                    dot_color: parse_hex_color(&meta.group_accent_hexes[cur_idx]),
                    label: i18n.tr("切换本组颜色", "Set Group Color"),
                    shortcut: String::new(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: true,
                });
                if meta.group_has_customization[cur_idx] {
                    list.push(MenuRow {
                        action: MenuActionKind::GroupResetMeta(cur_gid),
                        icon: Some(VectorIconId::ActionUndo),
                        dot_color: None,
                        label: i18n.tr("重置本组名称与颜色", "Reset Group Name & Color"),
                        shortcut: String::new(),
                        checked: false,
                        disabled: false,
                        danger: false,
                        has_submenu: false,
                    });
                }
                list.push(MenuRow {
                    action: MenuActionKind::GroupDissolveCurrent(cur_gid),
                    icon: Some(VectorIconId::ActionPinGroup),
                    dot_color: None,
                    label: i18n.tr("解散本组 (保留贴图)", "Ungroup (Keep Pins)"),
                    shortcut: String::new(),
                    checked: false,
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                });
                list.push(MenuRow {
                    action: MenuActionKind::GroupCloseCurrent(cur_gid),
                    icon: Some(VectorIconId::ActionClose),
                    dot_color: None,
                    label: i18n.tr("关闭本组全部贴图", "Close Group Pins"),
                    shortcut: String::new(),
                    checked: false,
                    disabled: false,
                    danger: true,
                    has_submenu: false,
                });
            }
            list.push(sep_row());
            list.push(MenuRow {
                action: MenuActionKind::GroupViewAll,
                icon: Some(VectorIconId::ActionArrangeGrid),
                dot_color: None,
                label: i18n.tr("按组查看：全部贴图", "View: All Pins"),
                shortcut: "Alt+0".into(),
                checked: meta.active_group_filter == -1,
                disabled: false,
                danger: false,
                has_submenu: false,
            });
            for gid in 1..=9i32 {
                let idx = gid as usize;
                if meta.group_counts[idx] > 0 {
                    let g_str = gid.to_string();
                    let name = meta.group_custom_names[idx]
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| i18n.tr_fmt("{0}组", "Group {0}", &[&g_str]));
                    list.push(MenuRow {
                        action: MenuActionKind::GroupViewOnly(gid),
                        icon: None,
                        dot_color: parse_hex_color(&meta.group_accent_hexes[idx])
                            .or_else(|| parse_hex_color(GROUP_PALETTE_HEXES[idx - 1])),
                        label: i18n.tr_fmt("仅查看 {0}", "View Only {0}", &[&name]),
                        shortcut: format!("Alt+{gid}"),
                        checked: meta.active_group_filter == gid,
                        disabled: false,
                        danger: false,
                        has_submenu: false,
                    });
                }
            }
            list
        }
        PinSubmenuKind::GroupColor => {
            let cur_gid = inst.group_id.parse::<i32>().unwrap_or(0).max(1);
            let cur_hex = meta
                .group_accent_hexes
                .get((cur_gid as usize).min(9))
                .map(String::as_str)
                .unwrap_or("");
            GROUP_PALETTE_HEXES
                .iter()
                .enumerate()
                .map(|(slot, hex)| {
                    let (zh, en) = GROUP_COLOR_PRESET_NAMES
                        .get(slot)
                        .copied()
                        .unwrap_or(("主题色", "Accent"));
                    MenuRow {
                        action: MenuActionKind::GroupSetColorPreset(cur_gid, slot),
                        icon: None,
                        dot_color: parse_hex_color(hex),
                        label: i18n.tr(zh, en),
                        shortcut: String::new(),
                        checked: cur_hex.eq_ignore_ascii_case(hex),
                        disabled: false,
                        danger: false,
                        has_submenu: false,
                    }
                })
                .collect()
        }
        PinSubmenuKind::MultiPin => vec![
            MenuRow {
                action: MenuActionKind::ArrangeAll,
                icon: Some(VectorIconId::ActionArrangeGrid),
                dot_color: None,
                label: i18n.tr("网格整理全部贴图", "Arrange All Pins"),
                shortcut: String::new(),
                checked: false,
                disabled: meta.total_visible_pins == 0,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::MergeAllPinsToCollage,
                icon: Some(VectorIconId::ActionArrangeGrid),
                dot_color: None,
                label: i18n.tr("合并全部贴图为拼图...", "Merge Pins into Collage..."),
                shortcut: String::new(),
                checked: false,
                disabled: meta.total_visible_pins < 2,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::UndoClosePin,
                icon: Some(VectorIconId::ActionUndo),
                dot_color: None,
                label: i18n.tr("恢复最近关闭的贴图", "Restore Last Closed Pin"),
                shortcut: "Shift+F3".into(),
                checked: false,
                disabled: meta.closed_recycle_count == 0,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::ToggleHideAll,
                icon: Some(VectorIconId::ActionClickThrough),
                dot_color: None,
                label: if meta.all_hidden {
                    i18n.tr("显示全部贴图", "Show All Pins")
                } else {
                    i18n.tr("隐藏全部贴图", "Hide All Pins")
                },
                shortcut: meta.hide_all_shortcut_text.clone(),
                checked: meta.all_hidden,
                disabled: false,
                danger: false,
                has_submenu: false,
            },
            sep_row(),
            MenuRow {
                action: MenuActionKind::SetDblClick(PinDoubleClickAction::EditMarkup),
                icon: Some(VectorIconId::ActionAnnotator),
                dot_color: None,
                label: i18n.tr("双击动作：进入标注编辑", "Double-Click: Edit Markup"),
                shortcut: String::new(),
                checked: matches!(inst.double_click_action, PinDoubleClickAction::EditMarkup),
                disabled: false,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::SetDblClick(PinDoubleClickAction::Fold),
                icon: Some(VectorIconId::ActionFold),
                dot_color: None,
                label: i18n.tr("双击动作：折叠/展开", "Double-Click: Fold / Expand"),
                shortcut: String::new(),
                checked: matches!(inst.double_click_action, PinDoubleClickAction::Fold),
                disabled: false,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::SetDblClick(PinDoubleClickAction::Close),
                icon: Some(VectorIconId::ActionClose),
                dot_color: None,
                label: i18n.tr("双击动作：直接关闭", "Double-Click: Close Pin"),
                shortcut: String::new(),
                checked: matches!(inst.double_click_action, PinDoubleClickAction::Close),
                disabled: false,
                danger: false,
                has_submenu: false,
            },
            sep_row(),
            MenuRow {
                action: MenuActionKind::OpenPinSettings,
                icon: Some(VectorIconId::ActionPin),
                dot_color: None,
                label: i18n.tr("打开贴图设置...", "Pin Settings..."),
                shortcut: String::new(),
                checked: false,
                disabled: false,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::CloseOthers,
                icon: Some(VectorIconId::ActionClose),
                dot_color: None,
                label: i18n.tr("关闭其他贴图", "Close Other Pins"),
                shortcut: String::new(),
                checked: false,
                disabled: meta.total_visible_pins < 2,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::CloseAll,
                icon: Some(VectorIconId::ActionClose),
                dot_color: None,
                label: i18n.tr("关闭全部贴图", "Close All Pins"),
                shortcut: String::new(),
                checked: false,
                disabled: false,
                danger: true,
                has_submenu: false,
            },
        ],
        PinSubmenuKind::DoubleClickAction => vec![
            MenuRow {
                action: MenuActionKind::SetDblClick(PinDoubleClickAction::EditMarkup),
                icon: Some(VectorIconId::ActionAnnotator),
                dot_color: None,
                label: i18n.tr("进入标注编辑", "Edit Markup"),
                shortcut: String::new(),
                checked: matches!(inst.double_click_action, PinDoubleClickAction::EditMarkup),
                disabled: false,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::SetDblClick(PinDoubleClickAction::Fold),
                icon: Some(VectorIconId::ActionFold),
                dot_color: None,
                label: i18n.tr("折叠/展开缩略", "Fold / Expand"),
                shortcut: String::new(),
                checked: matches!(inst.double_click_action, PinDoubleClickAction::Fold),
                disabled: false,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::SetDblClick(PinDoubleClickAction::Close),
                icon: Some(VectorIconId::ActionClose),
                dot_color: None,
                label: i18n.tr("直接关闭贴图", "Close Pin Directly"),
                shortcut: String::new(),
                checked: matches!(inst.double_click_action, PinDoubleClickAction::Close),
                disabled: false,
                danger: false,
                has_submenu: false,
            },
        ],
        PinSubmenuKind::OcrScript => {
            let cur = inst.translate_bar.ocr_script_mode.as_str();
            OCR_SCRIPT_OPTIONS
                .iter()
                .enumerate()
                .map(|(idx, &(code, zh, en))| MenuRow {
                    action: MenuActionKind::SetOcrScript(idx),
                    icon: None,
                    dot_color: None,
                    label: i18n.tr(zh, en),
                    shortcut: String::new(),
                    checked: cur.eq_ignore_ascii_case(code)
                        || (cur.is_empty() && code == "auto"),
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                })
                .collect()
        }
        PinSubmenuKind::TranslateTarget => {
            let cur = inst.translate_bar.target_lang.as_str();
            TRANSLATE_TARGET_OPTIONS
                .iter()
                .enumerate()
                .map(|(idx, &(code, zh, en))| MenuRow {
                    action: MenuActionKind::SetTranslateTarget(idx),
                    icon: None,
                    dot_color: None,
                    label: i18n.tr(zh, en),
                    shortcut: String::new(),
                    checked: cur.eq_ignore_ascii_case(code)
                        || (code.starts_with(cur) && !cur.is_empty()),
                    disabled: false,
                    danger: false,
                    has_submenu: false,
                })
                .collect()
        }
        PinSubmenuKind::None => Vec::new(),
    }
}

pub(crate) fn compute_root_layout(rows: Vec<MenuRow>, scale: f32, rtl: bool) -> MenuLayoutMetrics {
    let w = (ROOT_W_DIP * scale).round();
    let pad_x = (PAD_X_DIP * scale).round();
    let pad_y = (PAD_Y_DIP * scale).round();
    let hdr_h = (HEADER_H_DIP * scale).round();
    let hdr_gap = (4.0 * scale).round();
    let btn_w = ((w - pad_x * 2.0 - hdr_gap * 5.0) / 6.0).floor();

    let mut header_rects = [RectF::default(); 6];
    for (i, slot) in header_rects.iter_mut().enumerate() {
        let vis_idx = if rtl { 5 - i } else { i };
        let x = pad_x + (vis_idx as f32) * (btn_w + hdr_gap);
        *slot = RectF::new(x, pad_y, x + btn_w, pad_y + hdr_h);
    }

    let mut y = pad_y + hdr_h + (6.0 * scale).round();
    let slider_h = (SLIDER_H_DIP * scale).round();
    let slider_row_rect = RectF::new(pad_x, y, w - pad_x, y + slider_h);
    let label_w = (72.0 * scale).round();
    let pill_w = (44.0 * scale).round();
    let slider_track_rect = if rtl {
        RectF::new(pad_x + pill_w + 8.0 * scale, y, w - pad_x - label_w, y + slider_h)
    } else {
        RectF::new(pad_x + label_w, y, w - pad_x - pill_w - 8.0 * scale, y + slider_h)
    };
    y += slider_h + (4.0 * scale).round();

    let mut row_rects = Vec::with_capacity(rows.len());
    for row in rows {
        let rh = if matches!(row.action, MenuActionKind::Separator) {
            (SEP_H_DIP * scale).round()
        } else {
            (ITEM_H_DIP * scale).round()
        };
        row_rects.push((RectF::new(pad_x, y, w - pad_x, y + rh), row));
        y += rh;
    }

    let total_h = (y + pad_y).round() as i32;
    MenuLayoutMetrics {
        win_w: w.round() as i32,
        win_h: total_h,
        header_rects,
        slider_track_rect,
        slider_row_rect,
        row_rects,
    }
}

pub(crate) fn compute_submenu_layout(rows: Vec<MenuRow>, scale: f32) -> MenuLayoutMetrics {
    let w = (SUB_W_DIP * scale).round();
    let pad_x = (PAD_X_DIP * scale).round();
    let pad_y = (PAD_Y_DIP * scale).round();
    let mut y = pad_y;
    let mut row_rects = Vec::with_capacity(rows.len());
    for row in rows {
        let rh = if matches!(row.action, MenuActionKind::Separator) {
            (SEP_H_DIP * scale).round()
        } else {
            (ITEM_H_DIP * scale).round()
        };
        row_rects.push((RectF::new(pad_x, y, w - pad_x, y + rh), row));
        y += rh;
    }
    MenuLayoutMetrics {
        win_w: w.round() as i32,
        win_h: (y + pad_y).round() as i32,
        header_rects: [RectF::default(); 6],
        slider_track_rect: RectF::default(),
        slider_row_rect: RectF::default(),
        row_rects,
    }
}
