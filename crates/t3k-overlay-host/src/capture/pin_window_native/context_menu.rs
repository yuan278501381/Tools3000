//! 16 语种微晶右键菜单与级联子菜单 (`pin_window_native/context_menu.rs`)。
//!
//! 1:1 复刻 `Tools3000_PinContextMenu`：
//! - 顶部 6 枚快捷图文栏（`50 DIP` 高：复制、标注、OCR、翻译、备注、关闭）；
//! - 实时不透明度滑块（`36 DIP`：10%~100% 拖拽/滚轮微调 + 50%/75%/100% 磁吸）；
//! - 分层菜单项（锁定/穿透/折叠/旋转翻转滤镜子菜单/分组子菜单/双击动作子菜单/保存/关闭其他与全部）+ 多屏翻转级联子菜单；
//! - 100% 接入 `OverlayI18n::global()` 16 语种词典 + RTL 镜像。

use t3k_capture_pin::{
    GROUP_PALETTE_HEXES, PinDoubleClickAction, compute_pin_context_menu_root_pos,
    compute_pin_context_menu_submenu_pos_dir, opacity_from_slider_x, slider_x_from_opacity,
};
use t3k_graphics::{
    ButtonPillState, ColorF, RectF, RectI, VectorIconId, draw_button_pill, draw_separator,
    parse_hex_color,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, IDC_ARROW, PostMessageW, SW_HIDE, ShowWindow, WA_INACTIVE,
    WM_ACTIVATE, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL,
};

use super::{
    CLASS_PIN_CONTEXT_MENU, lookup_pin_id_by_hwnd, register_hwnd_pin_id, unregister_hwnd_pin_id,
};
use crate::capture::pin_windows::{
    PinHostInstance, PinSubmenuKind, arrange_all_pins, assign_pin_to_group, close_all_pins,
    close_other_pins_action, close_pin_window, copy_pin_ocr_or_image, create_new_group_and_assign,
    fit_pin_to_screen, flip_pin_horizontal, flip_pin_vertical, handle_pin_edit_shortcut,
    handle_pin_f2_shortcut, pin_registry, query_work_area_for_rect, reset_pin_scale,
    rotate_pin_ccw, rotate_pin_cw, save_pin_image_to_disk, set_pin_double_click_action,
    set_pin_opacity, toggle_pin_always_on_top, toggle_pin_click_through, toggle_pin_fold,
    toggle_pin_grayscale, toggle_pin_invert, toggle_pin_lock, toggle_pin_ocr_mode,
    toggle_pin_translate_bar,
};
use crate::native_win::{
    color_to_d2d, compute_effective_ui_scale_for_point, draw_themed_card_with_backdrop_d2d,
    draw_themed_text_d2d, ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_PIN_CONTEXT_SUBMENU: &str = "Tools3000_PinContextSubmenu";

const HEADER_H_DIP: f32 = 50.0;
const SLIDER_H_DIP: f32 = 36.0;
const ITEM_H_DIP: f32 = 32.0;
const SEP_H_DIP: f32 = 9.0;
const PAD_X_DIP: f32 = 8.0;
const PAD_Y_DIP: f32 = 8.0;
const ROOT_W_DIP: f32 = 316.0;
const SUB_W_DIP: f32 = 248.0;

#[derive(Clone, Copy)]
pub(crate) enum MenuActionKind {
    Separator,
    ToggleAlwaysOnTop,
    ToggleLock,
    ToggleClickThrough,
    ToggleFold,
    OpenSubmenu(PinSubmenuKind),
    SaveImage,
    CopyImage,
    ArrangeAll,
    CloseOthers,
    CloseAll,
    RotateCw,
    RotateCcw,
    FlipH,
    FlipV,
    Grayscale,
    Invert,
    ResetScale,
    FitScreen,
    GroupAssign(i32),
    GroupNew,
    GroupRemove,
    SetDblClick(PinDoubleClickAction),
}

#[derive(Clone)]
pub(crate) struct MenuRow {
    pub action: MenuActionKind,
    pub icon: Option<VectorIconId>,
    pub dot_color: Option<ColorF>,
    pub label: String,
    pub shortcut: String,
    pub checked: bool,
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

pub(crate) fn build_root_rows(inst: &PinHostInstance, group_counts: &[usize; 7]) -> Vec<MenuRow> {
    let i18n = OverlayI18n::global();
    let sep = || MenuRow {
        action: MenuActionKind::Separator,
        icon: None,
        dot_color: None,
        label: String::new(),
        shortcut: String::new(),
        checked: false,
        danger: false,
        has_submenu: false,
    };
    let mut rows = vec![
        MenuRow {
            action: MenuActionKind::ToggleAlwaysOnTop,
            icon: Some(VectorIconId::ActionPin),
            dot_color: None,
            label: i18n.tr("始终置顶", "Always on Top"),
            shortcut: "P".into(),
            checked: inst.always_on_top,
            danger: false,
            has_submenu: false,
        },
        MenuRow {
            action: MenuActionKind::ToggleLock,
            icon: Some(VectorIconId::ActionLock),
            dot_color: None,
            label: i18n.tr("锁定位置与缩放", "Lock Position & Zoom"),
            shortcut: "L".into(),
            checked: inst.locked,
            danger: false,
            has_submenu: false,
        },
        MenuRow {
            action: MenuActionKind::ToggleClickThrough,
            icon: Some(VectorIconId::ActionClickThrough),
            dot_color: None,
            label: i18n.tr("鼠标穿透 (幽灵模式)", "Click-Through (Ghost)"),
            shortcut: "F4".into(),
            checked: inst.click_through,
            danger: false,
            has_submenu: false,
        },
        MenuRow {
            action: MenuActionKind::ToggleFold,
            icon: Some(VectorIconId::ActionFold),
            dot_color: None,
            label: i18n.tr("折叠胶囊 (M)", "Fold Capsule (M)"),
            shortcut: "M".into(),
            checked: inst.collapsed,
            danger: false,
            has_submenu: false,
        },
        sep(),
        MenuRow {
            action: MenuActionKind::OpenSubmenu(PinSubmenuKind::Transform),
            icon: Some(VectorIconId::ActionRotateCw),
            dot_color: None,
            label: i18n.tr("旋转翻转与滤镜", "Transform & Filters"),
            shortcut: String::new(),
            checked: false,
            danger: false,
            has_submenu: true,
        },
        MenuRow {
            action: MenuActionKind::OpenSubmenu(PinSubmenuKind::Group),
            icon: Some(VectorIconId::ActionPinGroup),
            dot_color: None,
            label: i18n.tr("加入贴图分组", "Assign to Group"),
            shortcut: String::new(),
            checked: false,
            danger: false,
            has_submenu: true,
        },
        MenuRow {
            action: MenuActionKind::OpenSubmenu(PinSubmenuKind::DoubleClickAction),
            icon: Some(VectorIconId::ActionSettings),
            dot_color: None,
            label: i18n.tr("双击贴图动作", "Double-Click Action"),
            shortcut: String::new(),
            checked: false,
            danger: false,
            has_submenu: true,
        },
        sep(),
        MenuRow {
            action: MenuActionKind::SaveImage,
            icon: Some(VectorIconId::ActionSave),
            dot_color: None,
            label: i18n.tr("保存图片 (Ctrl+S)", "Save Image (Ctrl+S)"),
            shortcut: "Ctrl+S".into(),
            checked: false,
            danger: false,
            has_submenu: false,
        },
        MenuRow {
            action: MenuActionKind::CopyImage,
            icon: Some(VectorIconId::ActionCopy),
            dot_color: None,
            label: i18n.tr("复制贴图 (Ctrl+C)", "Copy Pin (Ctrl+C)"),
            shortcut: "Ctrl+C".into(),
            checked: false,
            danger: false,
            has_submenu: false,
        },
        sep(),
        MenuRow {
            action: MenuActionKind::ArrangeAll,
            icon: Some(VectorIconId::ActionArrangeGrid),
            dot_color: None,
            label: i18n.tr("整理全部贴图", "Arrange All Pins"),
            shortcut: String::new(),
            checked: false,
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
            danger: true,
            has_submenu: false,
        },
    ];
    let cur_gid = inst.group_id.parse::<usize>().unwrap_or(0);
    for r in &mut rows {
        if matches!(r.action, MenuActionKind::OpenSubmenu(PinSubmenuKind::Group)) {
            if (1..=6).contains(&cur_gid) {
                r.dot_color = parse_hex_color(GROUP_PALETTE_HEXES[cur_gid - 1]);
                let cnt = group_counts[cur_gid];
                if cnt > 0 {
                    r.shortcut = format!("{cnt}");
                }
            } else if (1..=12).contains(&cur_gid) {
                r.dot_color = parse_hex_color(GROUP_PALETTE_HEXES[cur_gid - 1]);
            }
        }
    }
    rows
}

fn build_submenu_rows(
    inst: &PinHostInstance,
    kind: PinSubmenuKind,
    group_counts: &[usize; 7],
) -> Vec<MenuRow> {
    let i18n = OverlayI18n::global();
    let sep = || MenuRow {
        action: MenuActionKind::Separator,
        icon: None,
        dot_color: None,
        label: String::new(),
        shortcut: String::new(),
        checked: false,
        danger: false,
        has_submenu: false,
    };
    match kind {
        PinSubmenuKind::Transform => vec![
            MenuRow {
                action: MenuActionKind::RotateCw,
                icon: Some(VectorIconId::ActionRotateCw),
                dot_color: None,
                label: i18n.tr("顺时针旋转 90°", "Rotate Right 90°"),
                shortcut: "R".into(),
                checked: false,
                danger: false,
                has_submenu: false,
            },
            MenuRow {
                action: MenuActionKind::RotateCcw,
                icon: Some(VectorIconId::ActionRotateCcw),
                dot_color: None,
                label: i18n.tr("逆时针旋转 90°", "Rotate Left 90°"),
                shortcut: String::new(),
                checked: false,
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
                danger: false,
                has_submenu: false,
            },
            sep(),
            MenuRow {
                action: MenuActionKind::Grayscale,
                icon: Some(VectorIconId::ActionGrayscale),
                dot_color: None,
                label: i18n.tr("灰度黑白", "Grayscale"),
                shortcut: "G".into(),
                checked: inst.grayscale,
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
                danger: false,
                has_submenu: false,
            },
            sep(),
            MenuRow {
                action: MenuActionKind::ResetScale,
                icon: Some(VectorIconId::ActionResetScale),
                dot_color: None,
                label: i18n.tr("重置缩放 (100%)", "Reset Zoom (100%)"),
                shortcut: "0".into(),
                checked: (inst.zoom_scale - 1.0).abs() < 0.01,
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
                danger: false,
                has_submenu: false,
            },
        ],
        PinSubmenuKind::Group => {
            let mut list = Vec::new();
            let cur_gid = inst.group_id.parse::<i32>().unwrap_or(0);
            for gid in 1..=6i32 {
                let col = parse_hex_color(GROUP_PALETTE_HEXES[(gid - 1) as usize]);
                let g_str = gid.to_string();
                let mut lbl = i18n.tr_fmt("{0}组", "Group {0}", &[&g_str]);
                let cnt = group_counts[gid as usize];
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
                    danger: false,
                    has_submenu: false,
                });
            }
            list.push(sep());
            list.push(MenuRow {
                action: MenuActionKind::GroupNew,
                icon: Some(VectorIconId::ActionPinGroup),
                dot_color: None,
                label: i18n.tr("+ 新组", "+ Group"),
                shortcut: String::new(),
                checked: false,
                danger: false,
                has_submenu: false,
            });
            if cur_gid > 0 {
                list.push(MenuRow {
                    action: MenuActionKind::GroupRemove,
                    icon: Some(VectorIconId::ActionClose),
                    dot_color: None,
                    label: i18n.tr("移出当前分组", "Remove from Group"),
                    shortcut: "Ctrl+0".into(),
                    checked: false,
                    danger: false,
                    has_submenu: false,
                });
            }
            list
        }
        PinSubmenuKind::DoubleClickAction => vec![
            MenuRow {
                action: MenuActionKind::SetDblClick(PinDoubleClickAction::EditMarkup),
                icon: Some(VectorIconId::ActionAnnotator),
                dot_color: None,
                label: i18n.tr("进入标注编辑", "Edit Markup"),
                shortcut: String::new(),
                checked: matches!(inst.double_click_action, PinDoubleClickAction::EditMarkup),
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
                danger: false,
                has_submenu: false,
            },
        ],
        _ => Vec::new(),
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

fn compute_submenu_layout(rows: Vec<MenuRow>, scale: f32) -> MenuLayoutMetrics {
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

fn collect_group_counts_locked(insts: &std::collections::HashMap<u64, PinHostInstance>) -> [usize; 7] {
    let mut counts = [0usize; 7];
    for inst in insts.values() {
        if let Ok(g) = inst.group_id.parse::<usize>()
            && (1..=6).contains(&g)
        {
            counts[g] += 1;
        }
    }
    counts
}

/// 隐藏右键主菜单及其级联子菜单。
pub fn hide_pin_context_menu_window(inst: &mut PinHostInstance) {
    inst.context_menu.visible = false;
    inst.context_menu.active_submenu.visible = false;
    inst.context_menu.active_submenu.kind = PinSubmenuKind::None;
    hide_native_window(
        &format!("pin_menu_{}", inst.pin_id),
        inst.context_menu.hwnd_raw,
    );
    hide_native_window(
        &format!("pin_submenu_{}", inst.pin_id),
        inst.context_menu.submenu_hwnd_raw,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_context_menu_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    style: t3k_graphics::FloatingOverlayStyle,
    bg_ctx: Option<&t3k_graphics::GlassBackdropContext>,
    metrics: &MenuLayoutMetrics,
    ui_scale: f32,
    rtl: bool,
    opacity: f32,
    hovered_header: Option<usize>,
    hovered_item: Option<usize>,
) {
    let i18n = OverlayI18n::global();
    let header_specs: [(VectorIconId, String, bool); 6] = [
        (VectorIconId::ActionCopy, i18n.tr("复制", "Copy"), false),
        (VectorIconId::ActionAnnotator, i18n.tr("标注", "Annotate"), false),
        (VectorIconId::ActionExtractText, i18n.tr("识字", "OCR"), false),
        (VectorIconId::ActionTranslate, i18n.tr("译文", "Translate"), false),
        (VectorIconId::ActionNote, i18n.tr("备注", "Note"), false),
        (VectorIconId::ActionClose, i18n.tr("关闭", "Close"), true),
    ];
    let opacity_label = i18n.tr("不透明度", "Opacity");
    let pct_label = format!("{}%", (opacity * 100.0).round() as i32);

    let w = metrics.win_w as f32;
    let h = metrics.win_h as f32;
    draw_themed_card_with_backdrop_d2d(rt, w, h, 12.0 * ui_scale, palette, style, bg_ctx);

    // 1. 顶部 6 枚快捷图文按钮
    for (idx, ((icon, lbl, is_danger), hrc)) in
        header_specs.iter().zip(metrics.header_rects.iter()).enumerate()
    {
        let is_hov = hovered_header == Some(idx);
        draw_button_pill(
            rt,
            *hrc,
            8.0 * ui_scale,
            &ButtonPillState {
                is_hovered: is_hov,
                is_active: false,
                is_danger: *is_danger,
                is_confirm: false,
                alpha: 1.0,
            },
            palette,
        );
        let fg = if *is_danger && is_hov {
            ColorF::rgb_u8(244, 63, 94, 1.0)
        } else {
            palette.primary_text
        };
        let icon_sz = 18.0 * ui_scale;
        let icx = (hrc.left + hrc.right) * 0.5;
        let icy = hrc.top + 16.0 * ui_scale;
        render_vector_icon_d2d(
            gfx,
            rt,
            *icon,
            RectF::new(
                icx - icon_sz * 0.5,
                icy - icon_sz * 0.5,
                icx + icon_sz * 0.5,
                icy + icon_sz * 0.5,
            ),
            fg,
            Some(1.6 * ui_scale),
        );
        draw_themed_text_d2d(
            gfx,
            rt,
            lbl,
            RectF::new(hrc.left + 2.0, hrc.top + 26.0 * ui_scale, hrc.right - 2.0, hrc.bottom - 2.0),
            fg,
            12.0,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }

    // 2. 实时不透明度滑块
    let sr = metrics.slider_row_rect;
    let tr = metrics.slider_track_rect;
    let label_rc = if rtl {
        RectF::new(tr.right + 6.0 * ui_scale, sr.top, sr.right, sr.bottom)
    } else {
        RectF::new(sr.left + 6.0 * ui_scale, sr.top, tr.left - 6.0 * ui_scale, sr.bottom)
    };
    let pct_rc = if rtl {
        RectF::new(sr.left, sr.top, tr.left - 6.0 * ui_scale, sr.bottom)
    } else {
        RectF::new(tr.right + 6.0 * ui_scale, sr.top, sr.right, sr.bottom)
    };
    draw_themed_text_d2d(
        gfx,
        rt,
        &opacity_label,
        label_rc,
        palette.secondary_text,
        12.0,
        TextWeight::Medium,
        if rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
    );
    draw_themed_text_d2d(
        gfx,
        rt,
        &pct_label,
        pct_rc,
        palette.primary_text,
        12.0,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
    );

    let track_cy = (tr.top + tr.bottom) * 0.5;
    let track_h = 5.0 * ui_scale;
    let knob_x = slider_x_from_opacity(opacity, tr.left, tr.right);
    if let Ok(track_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_border), None)
    } {
        let rr = rounded_rect(
            rect_f(tr.left, track_cy - track_h * 0.5, tr.right, track_cy + track_h * 0.5),
            track_h * 0.5,
        );
        unsafe {
            rt.FillRoundedRectangle(&rr, &track_br);
        }
    }
    if let Ok(fill_br) =
        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
    {
        let (fl, fr) = if rtl { (knob_x, tr.right) } else { (tr.left, knob_x) };
        let rr = rounded_rect(
            rect_f(fl, track_cy - track_h * 0.5, fr, track_cy + track_h * 0.5),
            track_h * 0.5,
        );
        unsafe {
            rt.FillRoundedRectangle(&rr, &fill_br);
        }
        let ell = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
            point: windows_numerics::Vector2 { x: knob_x, y: track_cy },
            radiusX: 6.5 * ui_scale,
            radiusY: 6.5 * ui_scale,
        };
        unsafe {
            rt.FillEllipse(&ell, &fill_br);
        }
    }

    // 3. 分层菜单行
    draw_menu_rows_d2d(gfx, rt, &metrics.row_rects, hovered_item, ui_scale, rtl, palette);
}

fn try_collect_group_counts() -> [usize; 7] {
    pin_registry()
        .try_lock()
        .map(|reg| collect_group_counts_locked(&reg.instances))
        .unwrap_or([0usize; 7])
}

/// 同步贴图 16 语种微晶右键菜单 `Tools3000_PinContextMenu`。
pub fn sync_pin_context_menu(inst: &mut PinHostInstance) -> Result<(), String> {
    let counts = try_collect_group_counts();
    sync_pin_context_menu_with_counts(inst, &counts)
}

pub(crate) fn sync_pin_context_menu_with_counts(
    inst: &mut PinHostInstance,
    counts: &[usize; 7],
) -> Result<(), String> {
    if !inst.context_menu.visible {
        hide_pin_context_menu_window(inst);
        return Ok(());
    }

    let ui_scale =
        compute_effective_ui_scale_for_point((inst.context_menu.screen_x, inst.context_menu.screen_y))
            .clamp(1.0, 2.5);
    let rtl = OverlayI18n::global().is_rtl();
    let rows = build_root_rows(inst, counts);
    let metrics = compute_root_layout(rows, ui_scale, rtl);
    let work = query_work_area_for_rect(RectI::from_xywh(
        inst.context_menu.screen_x,
        inst.context_menu.screen_y,
        metrics.win_w,
        metrics.win_h,
    ));
    let pos = compute_pin_context_menu_root_pos(
        inst.context_menu.screen_x,
        inst.context_menu.screen_y,
        metrics.win_w,
        metrics.win_h,
        work,
        0,
    );
    let rect = RectI::from_xywh(pos.x, pos.y, metrics.win_w, metrics.win_h);

    let hwnd = ensure_layered_popup_window(
        &mut inst.context_menu.hwnd_raw,
        CLASS_PIN_CONTEXT_MENU,
        "Tools3000 Pin Context Menu",
        Some(pin_context_menu_wnd_proc),
        IDC_ARROW,
        rect,
        false,
        false,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(rect, &snap);
    let hovered_header = inst.context_menu.hovered_header;
    let hovered_item = inst.context_menu.hovered_item;
    let opacity = inst.opacity;

    present_layered_glass_d2d_window(
        &format!("pin_menu_{}", inst.pin_id),
        hwnd,
        rect,
        12,
        252,
        false,
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_pin_context_menu_scene_d2d(
                gfx,
                rt,
                palette,
                style,
                bg_ctx,
                &metrics,
                ui_scale,
                rtl,
                opacity,
                hovered_header,
                hovered_item,
            );
        },
    )?;

    if inst.context_menu.active_submenu.visible {
        let _ = sync_pin_context_submenu(inst, rect, counts);
    } else {
        hide_native_window(
            &format!("pin_submenu_{}", inst.pin_id),
            inst.context_menu.submenu_hwnd_raw,
        );
    }
    Ok(())
}

fn sync_pin_context_submenu(
    inst: &mut PinHostInstance,
    parent_rect: RectI,
    counts: &[usize; 7],
) -> Result<(), String> {
    let kind = inst.context_menu.active_submenu.kind;
    if !inst.context_menu.active_submenu.visible || kind == PinSubmenuKind::None {
        hide_native_window(
            &format!("pin_submenu_{}", inst.pin_id),
            inst.context_menu.submenu_hwnd_raw,
        );
        return Ok(());
    }
    let ui_scale =
        compute_effective_ui_scale_for_point((parent_rect.left, parent_rect.top)).clamp(1.0, 2.5);
    let rtl = OverlayI18n::global().is_rtl();
    let rows = build_submenu_rows(inst, kind, counts);
    let metrics = compute_submenu_layout(rows, ui_scale);
    let work = query_work_area_for_rect(parent_rect);
    let anchor_y = inst.context_menu.active_submenu.rect.top.max(parent_rect.top);
    let pos = compute_pin_context_menu_submenu_pos_dir(
        parent_rect,
        anchor_y,
        metrics.win_w,
        metrics.win_h,
        work,
        0,
        3,
        rtl,
    );
    let rect = RectI::from_xywh(pos.x, pos.y, metrics.win_w, metrics.win_h);
    inst.context_menu.active_submenu.rect = rect;

    let hwnd = ensure_layered_popup_window(
        &mut inst.context_menu.submenu_hwnd_raw,
        CLASS_PIN_CONTEXT_SUBMENU,
        "Tools3000 Pin Submenu",
        Some(pin_context_submenu_wnd_proc),
        IDC_ARROW,
        rect,
        false,
        true,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(rect, &snap);
    let hovered = inst.context_menu.active_submenu.hovered_index;

    present_layered_glass_d2d_window(
        &format!("pin_submenu_{}", inst.pin_id),
        hwnd,
        rect,
        10,
        252,
        true,
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            draw_themed_card_with_backdrop_d2d(
                rt,
                metrics.win_w as f32,
                metrics.win_h as f32,
                10.0 * ui_scale,
                palette,
                style,
                bg_ctx,
            );
            draw_menu_rows_d2d(gfx, rt, &metrics.row_rects, hovered, ui_scale, rtl, palette);
        },
    )
}

fn draw_menu_rows_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    row_rects: &[(RectF, MenuRow)],
    hovered_idx: Option<usize>,
    scale: f32,
    rtl: bool,
    palette: &t3k_graphics::ThemePalette,
) {
    for (idx, (r, row)) in row_rects.iter().enumerate() {
        if matches!(row.action, MenuActionKind::Separator) {
            let cy = (r.top + r.bottom) * 0.5;
            if let Ok(br) =
                unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_border), None) }
            {
                unsafe {
                    rt.DrawLine(
                        windows_numerics::Vector2 { x: r.left + 8.0, y: cy },
                        windows_numerics::Vector2 { x: r.right - 8.0, y: cy },
                        &br,
                        1.0,
                        None,
                    );
                }
            }
            let _ = draw_separator;
            continue;
        }

        let is_hov = hovered_idx == Some(idx);
        draw_button_pill(
            rt,
            *r,
            7.0 * scale,
            &ButtonPillState {
                is_hovered: is_hov,
                is_active: row.checked && !is_hov,
                is_danger: row.danger,
                is_confirm: false,
                alpha: 1.0,
            },
            palette,
        );

        let text_col = if row.danger && is_hov {
            ColorF::rgb_u8(244, 63, 94, 1.0)
        } else if row.checked {
            palette.accent
        } else {
            palette.primary_text
        };

        let lead_w = 28.0 * scale;
        let trail_w = 54.0 * scale;
        let lead_rc = if rtl {
            RectF::new(r.right - lead_w, r.top, r.right, r.bottom)
        } else {
            RectF::new(r.left, r.top, r.left + lead_w, r.bottom)
        };

        if let Some(dot_col) = row.dot_color {
            let cx = (lead_rc.left + lead_rc.right) * 0.5;
            let cy = (lead_rc.top + lead_rc.bottom) * 0.5;
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(dot_col), None) } {
                let ell = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                    point: windows_numerics::Vector2 { x: cx, y: cy },
                    radiusX: 5.5 * scale,
                    radiusY: 5.5 * scale,
                };
                unsafe {
                    rt.FillEllipse(&ell, &br);
                }
            }
        } else if let Some(icon) = row.icon {
            let icon_sz = 16.0 * scale;
            let cx = (lead_rc.left + lead_rc.right) * 0.5;
            let cy = (lead_rc.top + lead_rc.bottom) * 0.5;
            render_vector_icon_d2d(
                gfx,
                rt,
                icon,
                RectF::new(cx - icon_sz * 0.5, cy - icon_sz * 0.5, cx + icon_sz * 0.5, cy + icon_sz * 0.5),
                text_col,
                Some(1.55 * scale),
            );
        }

        let lbl_rc = if rtl {
            RectF::new(r.left + trail_w, r.top, lead_rc.left - 4.0, r.bottom)
        } else {
            RectF::new(lead_rc.right + 4.0, r.top, r.right - trail_w, r.bottom)
        };
        draw_themed_text_d2d(
            gfx,
            rt,
            &row.label,
            lbl_rc,
            text_col,
            12.4,
            TextWeight::Medium,
            if rtl { TextAlign::Trailing } else { TextAlign::Leading },
            TextParaAlign::Center,
        );

        let trail_rc = if rtl {
            RectF::new(r.left + 8.0 * scale, r.top, r.left + trail_w, r.bottom)
        } else {
            RectF::new(r.right - trail_w, r.top, r.right - 8.0 * scale, r.bottom)
        };
        if row.has_submenu {
            let sz = 14.0 * scale;
            let cx = if rtl { trail_rc.left + sz * 0.5 } else { trail_rc.right - sz * 0.5 };
            let cy = (trail_rc.top + trail_rc.bottom) * 0.5;
            render_vector_icon_d2d(
                gfx,
                rt,
                if rtl { VectorIconId::ActionCollapse } else { VectorIconId::UiChevronRight },
                RectF::new(cx - sz * 0.5, cy - sz * 0.5, cx + sz * 0.5, cy + sz * 0.5),
                palette.secondary_text,
                Some(1.5 * scale),
            );
        } else if row.checked {
            let sz = 14.0 * scale;
            let cx = if rtl { trail_rc.left + sz * 0.5 } else { trail_rc.right - sz * 0.5 };
            let cy = (trail_rc.top + trail_rc.bottom) * 0.5;
            render_vector_icon_d2d(
                gfx,
                rt,
                VectorIconId::ActionCheck,
                RectF::new(cx - sz * 0.5, cy - sz * 0.5, cx + sz * 0.5, cy + sz * 0.5),
                palette.accent,
                Some(1.8 * scale),
            );
        } else if !row.shortcut.is_empty() {
            draw_themed_text_d2d(
                gfx,
                rt,
                &row.shortcut,
                trail_rc,
                palette.muted_text,
                11.8,
                TextWeight::Medium,
                if rtl { TextAlign::Leading } else { TextAlign::Trailing },
                TextParaAlign::Center,
            );
        }
    }
}

fn dispatch_menu_action(pin_id: u64, action: MenuActionKind) {
    match action {
        MenuActionKind::Separator | MenuActionKind::OpenSubmenu(_) => {}
        MenuActionKind::ToggleAlwaysOnTop => toggle_pin_always_on_top(pin_id),
        MenuActionKind::ToggleLock => toggle_pin_lock(pin_id),
        MenuActionKind::ToggleClickThrough => toggle_pin_click_through(pin_id),
        MenuActionKind::ToggleFold => toggle_pin_fold(pin_id),
        MenuActionKind::SaveImage => {
            let _ = save_pin_image_to_disk(pin_id);
        }
        MenuActionKind::CopyImage => {
            let _ = copy_pin_ocr_or_image(pin_id);
        }
        MenuActionKind::ArrangeAll => arrange_all_pins(),
        MenuActionKind::CloseOthers => close_other_pins_action(pin_id),
        MenuActionKind::CloseAll => close_all_pins(),
        MenuActionKind::RotateCw => rotate_pin_cw(pin_id),
        MenuActionKind::RotateCcw => rotate_pin_ccw(pin_id),
        MenuActionKind::FlipH => flip_pin_horizontal(pin_id),
        MenuActionKind::FlipV => flip_pin_vertical(pin_id),
        MenuActionKind::Grayscale => toggle_pin_grayscale(pin_id),
        MenuActionKind::Invert => toggle_pin_invert(pin_id),
        MenuActionKind::ResetScale => reset_pin_scale(pin_id),
        MenuActionKind::FitScreen => fit_pin_to_screen(pin_id),
        MenuActionKind::GroupAssign(gid) => assign_pin_to_group(pin_id, gid),
        MenuActionKind::GroupNew => {
            let _ = create_new_group_and_assign(pin_id);
        }
        MenuActionKind::GroupRemove => assign_pin_to_group(pin_id, 0),
        MenuActionKind::SetDblClick(act) => set_pin_double_click_action(pin_id, act),
    }
}

fn close_menu_for_pin(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        hide_pin_context_menu_window(inst);
    }
}

unsafe extern "system" fn pin_context_menu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                let rtl = OverlayI18n::global().is_rtl();

                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                let counts = collect_group_counts_locked(&reg.instances);
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    let rows = build_root_rows(inst, &counts);
                    let metrics = compute_root_layout(rows, ui_scale, rtl);
                    if inst.context_menu.dragging_slider {
                        let op = opacity_from_slider_x(
                            x,
                            metrics.slider_track_rect.left,
                            metrics.slider_track_rect.right,
                        );
                        inst.opacity = op;
                        drop(reg);
                        set_pin_opacity(pin_id, op);
                        let mut reg2 = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                        let counts2 = collect_group_counts_locked(&reg2.instances);
                        if let Some(inst2) = reg2.instances.get_mut(&pin_id) {
                            let _ = sync_pin_context_menu_with_counts(inst2, &counts2);
                        }
                        return LRESULT(0);
                    }
                    let hh = metrics
                        .header_rects
                        .iter()
                        .position(|r| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom);
                    let hi = metrics.row_rects.iter().position(|(r, row)| {
                        !matches!(row.action, MenuActionKind::Separator)
                            && x >= r.left
                            && x <= r.right
                            && y >= r.top
                            && y <= r.bottom
                    });

                    let mut changed = false;
                    if inst.context_menu.hovered_header != hh {
                        inst.context_menu.hovered_header = hh;
                        changed = true;
                    }
                    if inst.context_menu.hovered_item != hi {
                        inst.context_menu.hovered_item = hi;
                        changed = true;
                        if let Some(row_idx) = hi
                            && let MenuActionKind::OpenSubmenu(kind) = metrics.row_rects[row_idx].1.action
                        {
                            inst.context_menu.active_submenu.kind = kind;
                            inst.context_menu.active_submenu.visible = true;
                            let row_top = inst.context_menu.screen_y
                                + metrics.row_rects[row_idx].0.top.round() as i32;
                            inst.context_menu.active_submenu.rect.top = row_top;
                        } else {
                            inst.context_menu.active_submenu.visible = false;
                        }
                    }
                    if changed {
                        let _ = sync_pin_context_menu_with_counts(inst, &counts);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                let counts = collect_group_counts_locked(&reg.instances);
                if let Some(inst) = reg.instances.get_mut(&pin_id)
                    && (inst.context_menu.hovered_header.is_some()
                        || inst.context_menu.hovered_item.is_some())
                {
                    inst.context_menu.hovered_header = None;
                    inst.context_menu.hovered_item = None;
                    let _ = sync_pin_context_menu_with_counts(inst, &counts);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                let rtl = OverlayI18n::global().is_rtl();

                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                let counts = collect_group_counts_locked(&reg.instances);
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    let rows = build_root_rows(inst, &counts);
                    let metrics = compute_root_layout(rows, ui_scale, rtl);
                    let sr = metrics.slider_row_rect;
                    if x >= metrics.slider_track_rect.left - 8.0
                        && x <= metrics.slider_track_rect.right + 8.0
                        && y >= sr.top
                        && y <= sr.bottom
                    {
                        inst.context_menu.dragging_slider = true;
                        let op = opacity_from_slider_x(
                            x,
                            metrics.slider_track_rect.left,
                            metrics.slider_track_rect.right,
                        );
                        inst.opacity = op;
                        unsafe {
                            let _ = SetCapture(hwnd);
                        }
                        drop(reg);
                        set_pin_opacity(pin_id, op);
                        let mut reg2 = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                        let counts2 = collect_group_counts_locked(&reg2.instances);
                        if let Some(inst2) = reg2.instances.get_mut(&pin_id) {
                            let _ = sync_pin_context_menu_with_counts(inst2, &counts2);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
                let rtl = OverlayI18n::global().is_rtl();

                enum ClickResult {
                    None,
                    SliderDone,
                    Header(usize),
                    Row(MenuActionKind),
                }
                let click_res = {
                    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    let counts = collect_group_counts_locked(&reg.instances);
                    if let Some(inst) = reg.instances.get_mut(&pin_id) {
                        if inst.context_menu.dragging_slider {
                            inst.context_menu.dragging_slider = false;
                            ClickResult::SliderDone
                        } else {
                            let rows = build_root_rows(inst, &counts);
                            let metrics = compute_root_layout(rows, ui_scale, rtl);
                            if let Some(hi) = metrics.header_rects.iter().position(|r| {
                                x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
                            }) {
                                ClickResult::Header(hi)
                            } else if let Some((_, row)) = metrics.row_rects.iter().find(|(r, row)| {
                                !matches!(row.action, MenuActionKind::Separator)
                                    && x >= r.left
                                    && x <= r.right
                                    && y >= r.top
                                    && y <= r.bottom
                            }) {
                                ClickResult::Row(row.action)
                            } else {
                                ClickResult::None
                            }
                        }
                    } else {
                        ClickResult::None
                    }
                };

                match click_res {
                    ClickResult::SliderDone | ClickResult::None => {}
                    ClickResult::Header(idx) => {
                        close_menu_for_pin(pin_id);
                        match idx {
                            0 => {
                                let _ = copy_pin_ocr_or_image(pin_id);
                            }
                            1 => handle_pin_edit_shortcut(pin_id),
                            2 => toggle_pin_ocr_mode(pin_id),
                            3 => toggle_pin_translate_bar(pin_id),
                            4 => handle_pin_f2_shortcut(pin_id),
                            5 => {
                                let _ = close_pin_window(pin_id);
                            }
                            _ => {}
                        }
                    }
                    ClickResult::Row(MenuActionKind::OpenSubmenu(_)) => {}
                    ClickResult::Row(act) => {
                        close_menu_for_pin(pin_id);
                        dispatch_menu_action(pin_id, act);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let delta = ((wparam.0 >> 16) as u16) as i16;
                let step = if delta > 0 { 0.05 } else { -0.05 };
                let new_op = {
                    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    reg.instances.get_mut(&pin_id).map(|inst| {
                        inst.opacity = (inst.opacity + step).clamp(0.10, 1.0);
                        inst.opacity
                    })
                };
                if let Some(op) = new_op {
                    set_pin_opacity(pin_id, op);
                    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    let counts = collect_group_counts_locked(&reg.instances);
                    if let Some(inst) = reg.instances.get_mut(&pin_id) {
                        let _ = sync_pin_context_menu_with_counts(inst, &counts);
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                close_menu_for_pin(pin_id);
            } else {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE {
                let next_hwnd = lparam.0;
                if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                    let sub_raw = pin_registry()
                        .try_lock()
                        .ok()
                        .and_then(|r| {
                            r.instances
                                .get(&pin_id)
                                .map(|i| i.context_menu.submenu_hwnd_raw)
                        })
                        .unwrap_or(0);
                    if next_hwnd == 0 || next_hwnd != sub_raw as isize {
                        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                    }
                } else {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                close_menu_for_pin(pin_id);
            } else {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn pin_context_submenu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);

                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                let counts = collect_group_counts_locked(&reg.instances);
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    let kind = inst.context_menu.active_submenu.kind;
                    let rows = build_submenu_rows(inst, kind, &counts);
                    let metrics = compute_submenu_layout(rows, ui_scale);
                    let hi = metrics.row_rects.iter().position(|(r, row)| {
                        !matches!(row.action, MenuActionKind::Separator)
                            && x >= r.left
                            && x <= r.right
                            && y >= r.top
                            && y <= r.bottom
                    });
                    if inst.context_menu.active_submenu.hovered_index != hi {
                        inst.context_menu.active_submenu.hovered_index = hi;
                        let parent_rc = inst.context_menu.active_submenu.rect;
                        let _ = sync_pin_context_submenu(inst, parent_rc, &counts);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);

                let picked = {
                    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    let counts = collect_group_counts_locked(&reg.instances);
                    reg.instances.get(&pin_id).and_then(|inst| {
                        let kind = inst.context_menu.active_submenu.kind;
                        let rows = build_submenu_rows(inst, kind, &counts);
                        let metrics = compute_submenu_layout(rows, ui_scale);
                        metrics
                            .row_rects
                            .iter()
                            .find(|(r, row)| {
                                !matches!(row.action, MenuActionKind::Separator)
                                    && x >= r.left
                                    && x <= r.right
                                    && y >= r.top
                                    && y <= r.bottom
                            })
                            .map(|(_, row)| row.action)
                    })
                };
                if let Some(act) = picked {
                    close_menu_for_pin(pin_id);
                    dispatch_menu_action(pin_id, act);
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE {
                let next_hwnd = lparam.0;
                if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                    let parent_raw = pin_registry()
                        .try_lock()
                        .ok()
                        .and_then(|r| {
                            r.instances
                                .get(&pin_id)
                                .map(|i| i.context_menu.hwnd_raw)
                        })
                        .unwrap_or(0);
                    if next_hwnd == 0 || next_hwnd != parent_raw as isize {
                        if let Some(parent_hwnd) =
                            (parent_raw != 0).then_some(HWND(parent_raw as *mut _))
                        {
                            let _ = unsafe {
                                PostMessageW(Some(parent_hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))
                            };
                        } else {
                            unsafe {
                                let _ = ShowWindow(hwnd, SW_HIDE);
                            }
                        }
                    }
                } else {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                close_menu_for_pin(pin_id);
            } else {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::pin_windows::build_pin_host_instance;
    use t3k_graphics::{ImageBuf, PixelFormat};

    #[test]
    fn context_menu_root_decouples_always_on_top_and_lock_with_real_group_counts() {
        let img = ImageBuf::new_zeroed(32, 32, PixelFormat::Bgra8Straight).unwrap();
        let mut inst = build_pin_host_instance(
            77,
            RectI::from_xywh(100, 100, 32, 32),
            96,
            1.0,
            1.0,
            false,
            true,
            false,
            "2".to_string(),
            String::new(),
            "ctx_test".to_string(),
            img,
            OverlayThemeHub::global().current_floating_style(),
        );
        inst.always_on_top = false;
        let counts = [0, 1, 4, 0, 0, 0, 0];
        let rows = build_root_rows(&inst, &counts);
        let top_row = rows
            .iter()
            .find(|r| matches!(r.action, MenuActionKind::ToggleAlwaysOnTop))
            .expect("ToggleAlwaysOnTop row");
        assert_eq!(top_row.shortcut, "P");
        assert!(!top_row.checked);
        let lock_row = rows
            .iter()
            .find(|r| matches!(r.action, MenuActionKind::ToggleLock))
            .expect("ToggleLock row");
        assert_eq!(lock_row.shortcut, "L");
        assert!(lock_row.checked);
        let group_row = rows
            .iter()
            .find(|r| matches!(r.action, MenuActionKind::OpenSubmenu(PinSubmenuKind::Group)))
            .expect("Group submenu row");
        assert_eq!(group_row.shortcut, "4");
    }
}
