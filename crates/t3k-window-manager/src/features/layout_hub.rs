// ─────────────────────────────────────────────────────────────────────────────
// features/layout_hub.rs — SnapZones v2 双层共视布局管理器
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::config::{WindowKitConfig, ZoneLayout, ZoneLayoutType};
use crate::core::geometry::{clamp_finite_f32, RectI};
use crate::core::i18n::{UiKey, WindowKitLanguage};
use crate::pal::LayoutThumbData;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(feature = "windows-pal")]
use crate::core::config::parse_hex_color;
#[cfg(feature = "windows-pal")]
use crate::core::constants::{
    FILE_LAYOUT_EDITOR_RESULT, HOST_EDITOR_RESULT_MSG_NAME, HOST_MESSAGE_WINDOW_CLASS,
};
#[cfg(feature = "windows-pal")]
use crate::core::geometry::clamp_i32_safe;
#[cfg(feature = "windows-pal")]
use crate::core::json::JsonValue;
#[cfg(feature = "windows-pal")]
use crate::core::topology::{
    ensure_window_rect_on_live_monitors, enumerate_virtual_desktop_topology,
};
#[cfg(feature = "windows-pal")]
use crate::core::win_utils::{
    enumerate_monitors, monitor_for_point, to_wide, write_text_file_atomic, MonitorInfo,
};
#[cfg(feature = "windows-pal")]
use crate::features::layout_editor::OpenEditorRequest;
#[cfg(feature = "windows-pal")]
use crate::pal::{
    overlay_graphics_renderer, overlay_ui_host, LayoutCardData, LayoutDesktopData,
    LayoutHubPreviewRenderParams, LayoutHubViewState, LayoutMonitorData, SharedGraphics,
    SlintThemeSpec, SlintUiEvent,
};
#[cfg(feature = "windows-pal")]
use crate::{wk_debug, wk_info, wk_warn};
#[cfg(feature = "windows-pal")]
use std::mem::size_of;
#[cfg(feature = "windows-pal")]
use std::path::Path;
#[cfg(feature = "windows-pal")]
use std::sync::atomic::{AtomicU32, Ordering};
#[cfg(feature = "windows-pal")]
use std::sync::Once;
#[cfg(feature = "windows-pal")]
use windows::core::PCWSTR;
#[cfg(feature = "windows-pal")]
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
#[cfg(feature = "windows-pal")]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(feature = "windows-pal")]
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, GetCursorPos, IsWindow,
    LoadCursorW, PostMessageW, RegisterClassExW, RegisterWindowMessageW, SetWindowPos, ShowWindow,
    CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
pub fn next_custom_layout_name(layouts: &[ZoneLayout], lang: WindowKitLanguage) -> String {
    let prefix = lang.text(UiKey::HubCustomLayoutPrefix);
    let mut n = 1usize;
    loop {
        let cand = format!("{prefix}{n}");
        if !layouts.iter().any(|l| l.name.eq_ignore_ascii_case(&cand)) {
            return cand;
        }
        n += 1;
    }
}

pub fn commit_layout_draft(
    original_id: &str,
    mut draft: ZoneLayout,
    default_horiz: bool,
    default_vert: bool,
    cfg: &mut WindowKitConfig,
) {
    if draft.name.trim().is_empty() {
        draft.name = original_id.to_string();
    }
    draft.default_horizontal = default_horiz;
    draft.default_vertical = default_vert;
    // 若设置了布局快捷键数字 0..=9 或设为横/竖屏默认布局，自动消除其他布局的冲突
    for other in &mut cfg.snap_zones.layouts {
        if other.id != original_id {
            if let Some(digit) = draft.hotkey_digit
                && other.hotkey_digit == Some(digit) {
                    other.hotkey_digit = None;
                }
            if default_horiz {
                other.default_horizontal = false;
            }
            if default_vert {
                other.default_vertical = false;
            }
        }
    }
    if let Some(slot) = cfg
        .snap_zones
        .layouts
        .iter_mut()
        .find(|l| l.id == original_id)
    {
        *slot = draft;
    }
}

pub fn duplicate_layout_in_config(
    source_id: &str,
    cfg: &mut WindowKitConfig,
    lang: WindowKitLanguage,
) -> Option<String> {
    let src = cfg.find_layout(source_id)?.clone();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let new_id = format!("custom_{ts}_{}", cfg.snap_zones.layouts.len());
    let suffix = lang.text(UiKey::HubCopySuffix);
    let base_name = lang.layout_display_name(&src);
    let new_name = format!("{}{}", base_name.trim(), suffix);
    let dup = src.clone_as_custom(new_id.clone(), new_name);
    cfg.snap_zones.layouts.push(dup);
    Some(new_id)
}

/// 删除自定义布局（系统预制内置模板受保护不可删除）：
/// 同步清理指向该布局的显示器/虚拟桌面绑定，并回退 activeLayoutId。
pub fn delete_custom_layout_in_config(layout_id: &str, cfg: &mut WindowKitConfig) -> bool {
    let is_custom = cfg
        .find_layout(layout_id)
        .map(|l| !l.built_in)
        .unwrap_or(false);
    if !is_custom {
        return false;
    }
    let deleted_idx = cfg.snap_zones.layouts.iter().position(|l| l.id == layout_id);
    let prev_id = deleted_idx.and_then(|idx| {
        cfg.snap_zones.layouts[..idx]
            .iter()
            .rev()
            .find(|l| l.layout_type != ZoneLayoutType::None)
            .map(|l| l.id.clone())
    });
    let next_id = deleted_idx.and_then(|idx| {
        cfg.snap_zones.layouts[idx + 1..]
            .iter()
            .find(|l| l.layout_type != ZoneLayoutType::None)
            .map(|l| l.id.clone())
    });
    cfg.snap_zones.layouts.retain(|l| l.id != layout_id);
    cfg.snap_zones
        .monitor_bindings
        .retain(|b| b.layout_id != layout_id);
    if cfg.snap_zones.active_layout_id == layout_id {
        cfg.snap_zones.active_layout_id = prev_id.or(next_id).unwrap_or_default();
    }
    true
}

/// 将布局管理器最新状态写盘并零阻塞通知 C++ 宿主持久化与同步 React 设置页
fn layout_thumbs_overlap(thumbs: &[LayoutThumbData]) -> bool {
    for i in 0..thumbs.len() {
        for j in (i + 1)..thumbs.len() {
            let a = &thumbs[i];
            let b = &thumbs[j];
            let ox = (a.rx + a.rw).min(b.rx + b.rw) - a.rx.max(b.rx);
            let oy = (a.ry + a.rh).min(b.ry + b.rh) - a.ry.max(b.ry);
            if ox > 0.015 && oy > 0.015 {
                return true;
            }
        }
    }
    false
}

fn build_normalized_thumbs(lay: &ZoneLayout, default_gap: i32) -> (Vec<LayoutThumbData>, bool) {
    if lay.layout_type == ZoneLayoutType::None {
        return (Vec::new(), false);
    }
    // 1:1 对标微软 PowerToys FancyZones「焦点」3 层立体阶梯缩略排版（左上向右下错落分明）
    if lay.layout_type == ZoneLayoutType::Focus {
        let count = lay.zone_count.clamp(1, 5);
        let step_x = if count <= 3 { 0.085 } else { 0.062 };
        let step_y = if count <= 3 { 0.095 } else { 0.068 };
        let card_w = clamp_finite_f32(0.72 - step_x * (count.saturating_sub(1) as f32), 0.46, 0.76);
        let card_h = clamp_finite_f32(0.76 - step_y * (count.saturating_sub(1) as f32), 0.48, 0.78);
        let total_w = card_w + step_x * (count.saturating_sub(1) as f32);
        let total_h = card_h + step_y * (count.saturating_sub(1) as f32);
        let base_x = ((1.0 - total_w) * 0.5).max(0.06);
        let base_y = ((1.0 - total_h) * 0.5).max(0.06);
        let mut thumbs = Vec::with_capacity(count);
        for i in 0..count {
            let layer_tier = if count <= 1 {
                2
            } else if i == 0 {
                0
            } else if i + 1 == count {
                2
            } else {
                1
            };
            thumbs.push(LayoutThumbData {
                rx: base_x + step_x * i as f32,
                ry: base_y + step_y * i as f32,
                rw: card_w,
                rh: card_h,
                layer: layer_tier,
            });
        }
        return (thumbs, count >= 2);
    }

    let ref_work = RectI::from_xywh(0, 0, 1000, 600);
    // 网格类缩略图保持工业制图级精准细缝，不显得松垮
    let gap = if lay.show_spacing {
        clamp_finite_f32(lay.effective_gap(default_gap) as f32 * 0.72, 10.0, 26.0) as i32
    } else {
        0
    };
    let zones = lay.resolve(ref_work, gap);
    let total = zones.len();
    let thumbs: Vec<LayoutThumbData> = zones
        .into_iter()
        .enumerate()
        .map(|(i, z)| {
            let layer = if total <= 1 {
                2
            } else if i == 0 {
                0
            } else if i + 1 == total {
                2
            } else {
                1
            };
            LayoutThumbData {
                rx: clamp_finite_f32(z.rect.left as f32 / 1000.0, 0.0, 1.0),
                ry: clamp_finite_f32(z.rect.top as f32 / 600.0, 0.0, 1.0),
                rw: clamp_finite_f32(z.rect.width() as f32 / 1000.0, 0.02, 1.0),
                rh: clamp_finite_f32(z.rect.height() as f32 / 600.0, 0.02, 1.0),
                layer,
            }
        })
        .collect();
    let layered = layout_thumbs_overlap(&thumbs);
    (thumbs, layered)
}

#[cfg(feature = "windows-pal")]
mod win_impl {
    use super::*;
    const LAYOUT_HUB_PREVIEW_CLASS: &str = "Tools3000_WindowKit_LayoutHubPreview";
    static HUB_HOST_RESULT_MSG: AtomicU32 = AtomicU32::new(0);
    
    fn hub_host_result_msg_id() -> u32 {
        let cached = HUB_HOST_RESULT_MSG.load(Ordering::Acquire);
        if cached != 0 {
            return cached;
        }
        let wide = to_wide(HOST_EDITOR_RESULT_MSG_NAME);
        let msg = unsafe { RegisterWindowMessageW(PCWSTR(wide.as_ptr())) };
        HUB_HOST_RESULT_MSG.store(msg, Ordering::Release);
        msg
    }
    
    // ─────────────────────────────────────────────────────────────────────────────
    // 1. 公开请求与回传结果契约
    // ─────────────────────────────────────────────────────────────────────────────
    
    pub struct OpenHubRequest {
        pub monitor_id: Option<String>,
        pub desktop_id: Option<String>,
        pub restore_settings_hwnd: Option<isize>,
        pub ui_lang: String,
    }
    
    pub enum HubEventOutcome {
        None,
        ConfigMutated,
        Closed,
        LaunchFullEditor(OpenEditorRequest),
    }
    
    // ─────────────────────────────────────────────────────────────────────────────
    // 2. 弹窗状态机与会话管理
    // ─────────────────────────────────────────────────────────────────────────────
    
    #[derive(Debug, Clone)]
    enum ActiveModal {
        TemplateEdit {
            original_id: String,
            draft: ZoneLayout,
            default_horiz: bool,
            default_vert: bool,
        },
        CustomProps {
            original_id: String,
            draft: ZoneLayout,
            default_horiz: bool,
            default_vert: bool,
        },
        NewLayout {
            name: String,
            is_canvas: bool,
        },
    }
    
    struct HubSession {
        preview_hwnd: Option<HWND>,
        monitors: Vec<MonitorInfo>,
        active_monitor_idx: usize,
        desktop_id: Option<String>,
        lang: WindowKitLanguage,
        restore_settings_hwnd: Option<isize>,
        win_rect: RectI,
        modal: Option<ActiveModal>,
        hidden_for_editor: bool,
    }
    
    pub struct LayoutHubManager {
        session: Option<HubSession>,
    }
    
    impl LayoutHubManager {
        pub fn new(_control_hwnd: HWND) -> Self {
            Self { session: None }
        }
    
        pub fn set_control_hwnd(&mut self, _hwnd: HWND) {}
    
        pub fn is_open(&self) -> bool {
            self.session.is_some()
        }
    
        pub fn is_visible(&self) -> bool {
            self.session
                .as_ref()
                .map(|s| !s.hidden_for_editor)
                .unwrap_or(false)
        }
    
        /// 打开双层共视布局管理器（底层 1:1 实时磨砂预览 + 前景 Slint Fluent 管理窗）
        pub fn open(
            &mut self,
            req: OpenHubRequest,
            cfg: &WindowKitConfig,
            gfx: Option<&SharedGraphics>,
            trace_id: &str,
        ) -> bool {
            if let Some(sess) = self.session.as_mut() {
                sess.hidden_for_editor = false;
                sess.lang = WindowKitLanguage::resolve_with_fallback(&req.ui_lang, &cfg.ui_lang);
                sess.monitors = enumerate_monitors();
                if sess.active_monitor_idx >= sess.monitors.len() {
                    sess.active_monitor_idx = 0;
                }
                if let Some(g) = gfx {
                    sess.render_preview_layer(cfg, g);
                }
                sess.push_to_slint(cfg, true);
                return true;
            }
    
            let monitors = enumerate_monitors();
            if monitors.is_empty() {
                return false;
            }
    
            let active_idx = req
                .monitor_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .and_then(|mid| {
                    monitors
                        .iter()
                        .position(|m| m.id.eq_ignore_ascii_case(mid))
                })
                .or_else(|| {
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                        monitor_for_point(pt.x, pt.y, &monitors)
                            .and_then(|m| monitors.iter().position(|x| x.id == m.id))
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
    
            let mon = &monitors[active_idx];
            let topo = enumerate_virtual_desktop_topology();
            let desktop_id = req
                .desktop_id
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    if topo.current_id.is_empty() {
                        None
                    } else {
                        Some(topo.current_id.clone())
                    }
                });
    
            let scale = cfg.effective_ui_scale(mon);
            let work = mon.work_rect;
            let ideal_w = ((1060.0 * scale).round() as i32)
                .min(work.width() - (64.0 * scale) as i32)
                .max(760.min(work.width()));
            let ideal_h = ((640.0 * scale).round() as i32)
                .min(work.height() - (64.0 * scale) as i32)
                .max(480.min(work.height()));
            let wx = work.left + (work.width() - ideal_w) / 2;
            let wy = work.top + (work.height() - ideal_h) / 2;
            let win_rect = RectI::from_xywh(wx, wy, ideal_w, ideal_h);
    
            let preview_hwnd = create_hub_preview_window();
            let lang = WindowKitLanguage::resolve_with_fallback(&req.ui_lang, &cfg.ui_lang);
    
            let sess = HubSession {
                preview_hwnd,
                monitors,
                active_monitor_idx: active_idx,
                desktop_id,
                lang,
                restore_settings_hwnd: req.restore_settings_hwnd,
                win_rect,
                modal: None,
                hidden_for_editor: false,
            };
    
            if let Some(g) = gfx {
                sess.render_preview_layer(cfg, g);
            }
            if !sess.push_to_slint(cfg, true) {
                if let Some(ph) = sess.preview_hwnd {
                    unsafe {
                        let _ = DestroyWindow(ph);
                    }
                }
                return false;
            }
    
            wk_info!(
                trace_id,
                "layoutHub",
                "opened Slint dual-layer LayoutHub on monitor='{}' desktop='{:?}'",
                sess.active_monitor().id,
                sess.desktop_id
            );
            self.session = Some(sess);
            true
        }
    
        /// 配置热刷新（例如用户在设置页实时切换语言、深浅色或动态主题色）时立刻联动已打开的 Hub
        pub fn refresh_theme_if_open(&mut self, cfg: &WindowKitConfig, gfx: Option<&SharedGraphics>) {
            let Some(sess) = self.session.as_mut() else {
                return;
            };
            sess.lang = cfg.resolved_language();
            if !sess.hidden_for_editor {
                if let Some(g) = gfx {
                    sess.render_preview_layer(cfg, g);
                }
                sess.push_to_slint(cfg, false);
            }
        }
    
        /// 临时隐身（进入 1:1 全屏 LayoutEditor 编辑区域期间）
        pub fn suspend_for_editor(&mut self) {
            if let Some(sess) = self.session.as_mut() {
                sess.hidden_for_editor = true;
                sess.modal = None;
                overlay_ui_host().hide_layout_hub();
                if let Some(ph) = sess.preview_hwnd {
                    unsafe {
                        let _ = ShowWindow(ph, SW_HIDE);
                    }
                }
            }
        }
    
        /// 从 1:1 全屏 LayoutEditor 返回后恢复双层共视 Hub，并刷新最新布局预览
        pub fn resume_from_editor(&mut self, cfg: &WindowKitConfig, gfx: Option<&SharedGraphics>) {
            if let Some(sess) = self.session.as_mut() {
                if !sess.hidden_for_editor {
                    return;
                }
                sess.hidden_for_editor = false;
                sess.monitors = enumerate_monitors();
                if sess.active_monitor_idx >= sess.monitors.len() {
                    sess.active_monitor_idx = 0;
                }
                if let Some(g) = gfx {
                    sess.render_preview_layer(cfg, g);
                }
                sess.push_to_slint(cfg, true);
            }
        }
    
        /// 多显示器拔插 / 旋转 / 分辨率变化 / 虚拟桌面切换时自愈刷新
        pub fn on_topology_changed(&mut self, cfg: &WindowKitConfig, gfx: Option<&SharedGraphics>) {
            let Some(sess) = self.session.as_mut() else {
                return;
            };
            let prev_mon_id = sess
                .monitors
                .get(sess.active_monitor_idx)
                .map(|m| m.id.clone())
                .unwrap_or_default();
            let new_mons = enumerate_monitors();
            if new_mons.is_empty() {
                return;
            }
            sess.active_monitor_idx = new_mons
                .iter()
                .position(|m| m.id.eq_ignore_ascii_case(&prev_mon_id))
                .unwrap_or(0);
            sess.monitors = new_mons;
    
            let topo = enumerate_virtual_desktop_topology();
            sess.desktop_id = if topo.current_id.is_empty() {
                None
            } else {
                Some(topo.current_id.clone())
            };
    
            let active_mon = sess.active_monitor().clone();
            let safe_rect = ensure_window_rect_on_live_monitors(
                &active_mon.id,
                None,
                sess.win_rect.width(),
                sess.win_rect.height(),
                Some(&active_mon),
                &sess.monitors,
            );
            let moved = safe_rect != sess.win_rect;
            sess.win_rect = safe_rect;
    
            if !sess.hidden_for_editor {
                if let Some(g) = gfx {
                    sess.render_preview_layer(cfg, g);
                }
                sess.push_to_slint(cfg, moved);
            }
        }
    
        pub fn close(&mut self, trace_id: &str) -> bool {
            let Some(sess) = self.session.take() else {
                return false;
            };
            let restore_settings = sess.restore_settings_hwnd.is_some();
            overlay_ui_host().hide_layout_hub();
            if let Some(ph) = sess.preview_hwnd {
                unsafe {
                    if IsWindow(Some(ph)).as_bool() {
                        let _ = ShowWindow(ph, SW_HIDE);
                        let _ = DestroyWindow(ph);
                    }
                }
            }
            wk_debug!(trace_id, "layoutHub", "closed Slint LayoutHub cleanly");
            restore_settings
        }
    
        /// 统一处理 Slint LayoutHubWindow 回传的全部交互事件
        pub fn handle_slint_event(
            &mut self,
            ev: &SlintUiEvent,
            cfg: &mut WindowKitConfig,
            config_dir: &Path,
            gfx: Option<&SharedGraphics>,
            trace_id: &str,
        ) -> HubEventOutcome {
            if self.session.is_none() {
                return HubEventOutcome::None;
            }
    
            if matches!(ev, SlintUiEvent::HubClosed) {
                let restore = self.close(trace_id);
                notify_host_hub_sync(cfg, config_dir, false, restore, trace_id);
                return HubEventOutcome::Closed;
            }
    
            let mut launch_editor: Option<OpenEditorRequest> = None;
            let mut mutated = false;
            let mut preview_dirty = false;
            let mut sync_ui = false;
    
            if let Some(sess) = self.session.as_mut() {
                match ev {
                    SlintUiEvent::HubSelectMonitor(idx) => {
                        let uidx = (*idx).max(0) as usize;
                        if uidx < sess.monitors.len() && uidx != sess.active_monitor_idx {
                            sess.active_monitor_idx = uidx;
                            preview_dirty = true;
                            sync_ui = true;
                        }
                    }
                    SlintUiEvent::HubSelectDesktop(id) => {
                        let clean = id.trim().to_string();
                        sess.desktop_id = if clean.is_empty() { None } else { Some(clean) };
                        preview_dirty = true;
                        sync_ui = true;
                    }
                    SlintUiEvent::HubSelectLayout(layout_id) => {
                        sess.bind_layout_to_active_monitor(layout_id, cfg);
                        mutated = true;
                        preview_dirty = true;
                        sync_ui = true;
                    }
                    SlintUiEvent::HubOpenTemplateEditor(layout_id) => {
                        if let Some(lay) = cfg.find_layout(layout_id).cloned()
                            && lay.built_in && lay.layout_type != ZoneLayoutType::None {
                                let dh = lay.default_horizontal;
                                let dv = lay.default_vertical;
                                sess.modal = Some(ActiveModal::TemplateEdit {
                                    original_id: lay.id.clone(),
                                    draft: lay,
                                    default_horiz: dh,
                                    default_vert: dv,
                                });
                                preview_dirty = true;
                                sync_ui = true;
                            }
                    }
                    SlintUiEvent::HubCustomMenuAction { action, layout_id } => match action.as_str() {
                        "edit" => {
                            if let Some(lay) = cfg.find_layout(layout_id).cloned() {
                                let dh = lay.default_horizontal;
                                let dv = lay.default_vertical;
                                sess.modal = Some(ActiveModal::CustomProps {
                                    original_id: lay.id.clone(),
                                    draft: lay,
                                    default_horiz: dh,
                                    default_vert: dv,
                                });
                                preview_dirty = true;
                                sync_ui = true;
                            }
                        }
                        "zones" => {
                            launch_editor = Some(sess.build_editor_request(
                                Some(layout_id.clone()),
                                None,
                                None,
                                false,
                            ));
                        }
                        "duplicate" => {
                            if let Some(new_id) = duplicate_layout_in_config(layout_id, cfg, sess.lang)
                            {
                                sess.bind_layout_to_active_monitor(&new_id, cfg);
                                mutated = true;
                                preview_dirty = true;
                                sync_ui = true;
                            }
                        }
                        "delete"
                            if delete_custom_layout_in_config(layout_id, cfg) => {
                                mutated = true;
                                preview_dirty = true;
                                sync_ui = true;
                            }
                        _ => {}
                    },
                    SlintUiEvent::HubOpenCreateModal => {
                        let next_name = next_custom_layout_name(&cfg.snap_zones.layouts, sess.lang);
                        sess.modal = Some(ActiveModal::NewLayout {
                            name: next_name,
                            is_canvas: false,
                        });
                        sync_ui = true;
                    }
                    SlintUiEvent::HubDraftPreviewChanged {
                        zone_count,
                        show_spacing,
                        spacing,
                        highlight_distance,
                    } => match sess.modal.as_mut() {
                        Some(ActiveModal::TemplateEdit { draft, .. }) => {
                            let max_c = if draft.layout_type == ZoneLayoutType::Focus {
                                10
                            } else {
                                12
                            };
                            draft.zone_count = clamp_i32_safe(*zone_count, 1, max_c) as usize;
                            draft.show_spacing = *show_spacing;
                            draft.gap = Some(clamp_i32_safe(*spacing, 0, 64));
                            draft.highlight_distance = Some(clamp_i32_safe(*highlight_distance, 0, 80));
                            draft.rebuild_template_geometry();
                            preview_dirty = true;
                            sync_ui = true;
                        }
                        Some(ActiveModal::CustomProps { draft, .. }) => {
                            draft.show_spacing = *show_spacing;
                            draft.gap = Some(clamp_i32_safe(*spacing, 0, 64));
                            draft.highlight_distance = Some(clamp_i32_safe(*highlight_distance, 0, 80));
                            preview_dirty = true;
                            sync_ui = true;
                        }
                        _ => {}
                    },
                    SlintUiEvent::HubModalSave {
                        name,
                        zone_count,
                        show_spacing,
                        spacing,
                        highlight_distance,
                        hotkey_index,
                        default_horizontal,
                        default_vertical,
                    } => match sess.modal.take() {
                        Some(ActiveModal::TemplateEdit {
                            original_id,
                            mut draft,
                            ..
                        }) => {
                            let max_c = if draft.layout_type == ZoneLayoutType::Focus {
                                10
                            } else {
                                12
                            };
                            draft.zone_count = clamp_i32_safe(*zone_count, 1, max_c) as usize;
                            draft.show_spacing = *show_spacing;
                            draft.gap = Some(clamp_i32_safe(*spacing, 0, 64));
                            draft.highlight_distance = Some(clamp_i32_safe(*highlight_distance, 0, 80));
                            draft.rebuild_template_geometry();
                            commit_layout_draft(
                                &original_id,
                                draft,
                                *default_horizontal,
                                *default_vertical,
                                cfg,
                            );
                            sess.bind_layout_to_active_monitor(&original_id, cfg);
                            mutated = true;
                            preview_dirty = true;
                            sync_ui = true;
                        }
                        Some(ActiveModal::CustomProps {
                            original_id,
                            mut draft,
                            ..
                        }) => {
                            let trimmed = name.trim();
                            if !trimmed.is_empty() {
                                draft.name = trimmed.to_string();
                            }
                            draft.hotkey_digit = if *hotkey_index >= 1 && *hotkey_index <= 10 {
                                Some((*hotkey_index - 1) as u8)
                            } else {
                                None
                            };
                            draft.highlight_distance = Some(clamp_i32_safe(*highlight_distance, 0, 80));
                            commit_layout_draft(
                                &original_id,
                                draft,
                                *default_horizontal,
                                *default_vertical,
                                cfg,
                            );
                            sess.bind_layout_to_active_monitor(&original_id, cfg);
                            mutated = true;
                            preview_dirty = true;
                            sync_ui = true;
                        }
                        _ => {}
                    },
                    SlintUiEvent::HubModalCancel => {
                        sess.modal = None;
                        preview_dirty = true;
                        sync_ui = true;
                    }
                    SlintUiEvent::HubModalDuplicate => {
                        let src_id = match &sess.modal {
                            Some(ActiveModal::TemplateEdit { original_id, .. })
                            | Some(ActiveModal::CustomProps { original_id, .. }) => {
                                Some(original_id.clone())
                            }
                            _ => None,
                        };
                        if let Some(id) = src_id {
                            sess.modal = None;
                            if let Some(new_id) = duplicate_layout_in_config(&id, cfg, sess.lang) {
                                sess.bind_layout_to_active_monitor(&new_id, cfg);
                                mutated = true;
                                preview_dirty = true;
                                sync_ui = true;
                            }
                        }
                    }
                    SlintUiEvent::HubModalDelete => {
                        let del_id = match &sess.modal {
                            Some(ActiveModal::CustomProps { original_id, .. }) => {
                                Some(original_id.clone())
                            }
                            _ => None,
                        };
                        if let Some(id) = del_id {
                            sess.modal = None;
                            if delete_custom_layout_in_config(&id, cfg) {
                                mutated = true;
                                preview_dirty = true;
                                sync_ui = true;
                            }
                        }
                    }
                    SlintUiEvent::HubModalOpenFullscreenZones => {
                        if let Some(ActiveModal::CustomProps {
                            original_id,
                            draft,
                            default_horiz,
                            default_vert,
                        }) = sess.modal.take()
                        {
                            commit_layout_draft(&original_id, draft, default_horiz, default_vert, cfg);
                            mutated = true;
                            launch_editor = Some(sess.build_editor_request(
                                Some(original_id),
                                None,
                                None,
                                false,
                            ));
                        }
                    }
                    SlintUiEvent::HubCreateConfirm { name, is_canvas } => {
                        sess.modal = None;
                        let clean_name = if name.trim().is_empty() {
                            next_custom_layout_name(&cfg.snap_zones.layouts, sess.lang)
                        } else {
                            name.trim().to_string()
                        };
                        let lay_type = if *is_canvas {
                            ZoneLayoutType::Canvas
                        } else {
                            ZoneLayoutType::Grid
                        };
                        launch_editor = Some(sess.build_editor_request(
                            None,
                            Some(lay_type),
                            Some(clean_name),
                            true,
                        ));
                    }
                    _ => {}
                }
    
                if launch_editor.is_none() {
                    if preview_dirty
                        && let Some(g) = gfx {
                            sess.render_preview_layer(cfg, g);
                        }
                    if sync_ui {
                        sess.push_to_slint(cfg, false);
                    }
                }
            }
    
            if mutated {
                notify_host_hub_sync(cfg, config_dir, true, false, trace_id);
            }
    
            if let Some(req) = launch_editor {
                self.suspend_for_editor();
                return HubEventOutcome::LaunchFullEditor(req);
            }
    
            if mutated {
                HubEventOutcome::ConfigMutated
            } else {
                HubEventOutcome::None
            }
        }
    }
    
    impl Drop for LayoutHubManager {
        fn drop(&mut self) {
            let _ = self.close("drop");
        }
    }
    
    // ─────────────────────────────────────────────────────────────────────────────
    // 3. 纯数据配置变更助手（100% 可单测）
    // ─────────────────────────────────────────────────────────────────────────────
    
    pub fn notify_host_hub_sync(
        cfg: &WindowKitConfig,
        config_dir: &Path,
        saved: bool,
        restore_settings: bool,
        trace_id: &str,
    ) {
        let out_path = config_dir.join(FILE_LAYOUT_EDITOR_RESULT);
        let mut ipc_payload = JsonValue::object();
        ipc_payload.insert("saved", JsonValue::Bool(saved));
        ipc_payload.insert("restoreSettings", JsonValue::Bool(restore_settings));
        ipc_payload.insert(
            "resultPath",
            JsonValue::String(out_path.to_string_lossy().into_owned()),
        );
        if saved {
            let mut root = JsonValue::object();
            root.insert("action", JsonValue::String("hubSync".to_string()));
            root.insert("saved", JsonValue::Bool(true));
            root.insert(
                "activeLayoutId",
                JsonValue::String(cfg.snap_zones.active_layout_id.clone()),
            );
            root.insert("zoneGap", JsonValue::from_i32(cfg.snap_zones.zone_gap));
            root.insert(
                "layouts",
                JsonValue::Array(cfg.snap_zones.layouts.iter().map(|l| l.to_json()).collect()),
            );
            let bindings: Vec<JsonValue> = cfg
                .snap_zones
                .monitor_bindings
                .iter()
                .map(|b| {
                    let mut o = JsonValue::object();
                    o.insert("monitorId", JsonValue::String(b.monitor_id.clone()));
                    o.insert("desktopId", JsonValue::String(b.desktop_id.clone()));
                    o.insert("layoutId", JsonValue::String(b.layout_id.clone()));
                    o
                })
                .collect();
            root.insert("monitorBindings", JsonValue::Array(bindings));

            if let Err(e) = write_text_file_atomic(&out_path, &root.to_string_pretty()) {
                wk_warn!(
                    trace_id,
                    "layoutHub",
                    "failed to write hubSync result: {}",
                    e
                );
            }
            ipc_payload.insert("action", JsonValue::String("hubSync".to_string()));
            ipc_payload.insert(
                "activeLayoutId",
                JsonValue::String(cfg.snap_zones.active_layout_id.clone()),
            );
            ipc_payload.insert("zoneGap", JsonValue::from_i32(cfg.snap_zones.zone_gap));
            ipc_payload.insert("result", root);
        }

        let ipc_ok = crate::pal::emit_host_event("editorResult", &ipc_payload.to_string_compact());
        if !ipc_ok {
            let cls = to_wide(HOST_MESSAGE_WINDOW_CLASS);
            if let Ok(host_hwnd) = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) }
                && !host_hwnd.0.is_null() {
                    let msg_id = hub_host_result_msg_id();
                    if msg_id != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                Some(host_hwnd),
                                msg_id,
                                WPARAM(if saved { 1 } else { 0 }),
                                LPARAM(if restore_settings { 1 } else { 0 }),
                            );
                        }
                    }
                }
        }
    }
    
    // ─────────────────────────────────────────────────────────────────────────────
    // 4. HubSession：Slint 视图模型构建 + 底层 1:1 磨砂全屏预览层
    // ─────────────────────────────────────────────────────────────────────────────
    
    impl HubSession {
        fn active_monitor(&self) -> &MonitorInfo {
            &self.monitors[self
                .active_monitor_idx
                .min(self.monitors.len().saturating_sub(1))]
        }
    
        fn scale(&self, cfg: &WindowKitConfig) -> f32 {
            cfg.effective_ui_scale(self.active_monitor())
        }
    
        fn current_layout_for_preview<'a>(&'a self, cfg: &'a WindowKitConfig) -> ZoneLayout {
            match &self.modal {
                Some(ActiveModal::TemplateEdit { draft, .. })
                | Some(ActiveModal::CustomProps { draft, .. }) => return draft.clone(),
                _ => {}
            }
            let mon = self.active_monitor();
            let did = if cfg.snap_zones.per_virtual_desktop {
                self.desktop_id.as_deref()
            } else {
                None
            };
            cfg.resolve_layout_for_monitor(mon, did).clone()
        }
    
        fn bind_layout_to_active_monitor(&self, layout_id: &str, cfg: &mut WindowKitConfig) {
            let mon_id = self.active_monitor().id.clone();
            let desktop = if cfg.snap_zones.per_virtual_desktop {
                self.desktop_id.as_deref().unwrap_or("")
            } else {
                ""
            };
            cfg.snap_zones
                .bind_monitor_layout(&mon_id, desktop, layout_id);
        }
    
        fn build_editor_request(
            &self,
            layout_id: Option<String>,
            initial_mode: Option<ZoneLayoutType>,
            custom_name: Option<String>,
            is_new_custom: bool,
        ) -> OpenEditorRequest {
            OpenEditorRequest {
                monitor_id: Some(self.active_monitor().id.clone()),
                desktop_id: self.desktop_id.clone(),
                layout_id,
                restore_settings_hwnd: self.restore_settings_hwnd,
                ui_lang: self.lang.tag().to_string(),
                return_to_hub: true,
                initial_mode,
                custom_name,
                is_new_custom,
            }
        }
    
        fn push_to_slint(&self, cfg: &WindowKitConfig, reposition_window: bool) -> bool {
            let active_mon = self.active_monitor();
            let did = if cfg.snap_zones.per_virtual_desktop {
                self.desktop_id.as_deref()
            } else {
                None
            };
            let active_layout_id = cfg.resolve_layout_for_monitor(active_mon, did).id.clone();
    
            let monitors: Vec<LayoutMonitorData> = self
                .monitors
                .iter()
                .enumerate()
                .map(|(i, m)| LayoutMonitorData {
                    index: i as i32,
                    badge_num: (i + 1).to_string(),
                    resolution: format!("{} × {}", m.physical_rect.width(), m.physical_rect.height()),
                    scale_text: format!("{}%", m.scale_percent),
                    friendly_name: m.friendly_name.clone(),
                    selected: i == self.active_monitor_idx,
                })
                .collect();
    
            let topo = enumerate_virtual_desktop_topology();
            let desktops: Vec<LayoutDesktopData> = topo
                .desktops
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    let label = if !d.name.trim().is_empty() {
                        d.name.clone()
                    } else {
                        self.lang.desktop_n(i + 1)
                    };
                    let active = self
                        .desktop_id
                        .as_deref()
                        .map(|cur| cur.eq_ignore_ascii_case(&d.id))
                        .unwrap_or(d.is_current);
                    LayoutDesktopData {
                        id: d.id.clone(),
                        label,
                        active,
                    }
                })
                .collect();
    
            let mut template_layouts = Vec::new();
            let mut custom_layouts = Vec::new();
            for lay in &cfg.snap_zones.layouts {
                let (thumbs, is_layered) = build_normalized_thumbs(lay, cfg.snap_zones.zone_gap);
                let card = LayoutCardData {
                    id: lay.id.clone(),
                    name: self.lang.layout_display_name(lay),
                    is_builtin: lay.built_in,
                    is_no_layout: lay.layout_type == ZoneLayoutType::None,
                    is_layered,
                    is_active: lay.id == active_layout_id,
                    hotkey_badge: lay
                        .hotkey_digit
                        .map(|d| format!("#{d}"))
                        .unwrap_or_default(),
                    thumbs,
                };
                if lay.built_in {
                    template_layouts.push(card);
                } else {
                    custom_layouts.push(card);
                }
            }
    
            let (
                modal_mode,
                modal_title,
                draft_layout_id,
                draft_name,
                draft_zone_count,
                draft_show_spacing,
                draft_spacing,
                draft_highlight_distance,
                draft_hotkey_index,
                draft_default_horizontal,
                draft_default_vertical,
                draft_create_canvas,
                draft_thumbs,
                draft_is_layered,
            ) = match &self.modal {
                None => (
                    0,
                    String::new(),
                    String::new(),
                    String::new(),
                    3,
                    true,
                    cfg.snap_zones.zone_gap,
                    cfg.snap_zones.edge_threshold_px,
                    0,
                    false,
                    false,
                    false,
                    Vec::new(),
                    false,
                ),
                Some(ActiveModal::TemplateEdit {
                    original_id,
                    draft,
                    default_horiz,
                    default_vert,
                }) => {
                    let dname = self.lang.layout_display_name(draft);
                    let title = self.lang.edit_named_title(&dname);
                    let (d_thumbs, d_layered) = build_normalized_thumbs(draft, cfg.snap_zones.zone_gap);
                    (
                        1,
                        title,
                        original_id.clone(),
                        dname,
                        draft.zone_count.max(1),
                        draft.show_spacing,
                        draft.gap.unwrap_or(cfg.snap_zones.zone_gap),
                        draft
                            .highlight_distance
                            .unwrap_or(cfg.snap_zones.edge_threshold_px),
                        0,
                        *default_horiz,
                        *default_vert,
                        false,
                        d_thumbs,
                        d_layered,
                    )
                }
                Some(ActiveModal::CustomProps {
                    original_id,
                    draft,
                    default_horiz,
                    default_vert,
                }) => {
                    let title = self.lang.edit_named_title(&draft.name);
                    let (d_thumbs, d_layered) = build_normalized_thumbs(draft, cfg.snap_zones.zone_gap);
                    (
                        2,
                        title,
                        original_id.clone(),
                        draft.name.clone(),
                        draft.zone_count.max(1),
                        draft.show_spacing,
                        draft.gap.unwrap_or(cfg.snap_zones.zone_gap),
                        draft
                            .highlight_distance
                            .unwrap_or(cfg.snap_zones.edge_threshold_px),
                        draft.hotkey_digit.map(|d| (d as i32) + 1).unwrap_or(0),
                        *default_horiz,
                        *default_vert,
                        false,
                        d_thumbs,
                        d_layered,
                    )
                }
                Some(ActiveModal::NewLayout { name, is_canvas }) => {
                    let title = self.lang.text(UiKey::HubCreateModalTitle).to_string();
                    (
                        3,
                        title,
                        String::new(),
                        name.clone(),
                        3,
                        true,
                        cfg.snap_zones.zone_gap,
                        cfg.snap_zones.edge_threshold_px,
                        0,
                        false,
                        false,
                        *is_canvas,
                        Vec::new(),
                        false,
                    )
                }
            };
    
            overlay_ui_host().show_or_update_layout_hub(LayoutHubViewState {
                theme: SlintThemeSpec {
                    dark: cfg.is_dark_theme(),
                    accent_hex: cfg.accent_color.clone(),
                    lang: self.lang,
                    ui_scale: cfg.user_ui_scale_multiplier(self.active_monitor()),
                },
                window_rect: self.win_rect,
                reposition_window,
                monitors,
                desktops,
                template_layouts,
                custom_layouts,
                modal_mode,
                modal_title,
                draft_layout_id,
                draft_name,
                draft_zone_count: draft_zone_count as i32,
                draft_show_spacing,
                draft_spacing,
                draft_highlight_distance,
                draft_hotkey_index,
                draft_default_horizontal,
                draft_default_vertical,
                draft_create_canvas,
                draft_is_layered,
                draft_thumbs,
            })
        }
    
        /// 渲染 Layer-1 底层 1:1 全屏通透磨砂实时分区预览（对标参考截图，绝不阻挡桌面任务栏）
        fn render_preview_layer(&self, cfg: &WindowKitConfig, gfx: &SharedGraphics) {
            let Some(ph) = self.preview_hwnd else {
                return;
            };
            let mon = self.active_monitor();
            let work = mon.work_rect;
            let w = work.width();
            let h = work.height();
            if w <= 0 || h <= 0 {
                return;
            }
            let layout = self.current_layout_for_preview(cfg);
            let gap = layout.effective_gap(cfg.snap_zones.zone_gap);
            let zones = layout.resolve(work, gap);
    
            let _ = gfx;
            let dark = cfg.is_dark_theme();
            let accent = parse_hex_color(&cfg.accent_color, [0.23, 0.51, 0.96]);
            let s = self.scale(cfg);
            let zone_rects: Vec<RectI> = zones.iter().map(|z| z.rect).collect();
            let _ = overlay_graphics_renderer().render_layout_hub_preview(&LayoutHubPreviewRenderParams {
                hwnd: ph,
                monitor_rect: work,
                zones: zone_rects,
                accent_rgb: accent,
                dark,
                dpi_scale: s,
            });
            unsafe {
                let _ = SetWindowPos(ph, Some(HWND_TOPMOST), work.left, work.top, w, h, SWP_NOACTIVATE);
                let _ = ShowWindow(ph, SW_SHOWNOACTIVATE);
            }
            // 确保前景 Slint LayoutHubWindow 始终严格位于底层磨砂预览正上方
            overlay_ui_host().raise_layout_hub_above_preview();
        }
    }
    
    fn create_hub_preview_window() -> Option<HWND> {
        static ONCE: Once = Once::new();
        let hinst = unsafe { HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0) };
        let cls = to_wide(LAYOUT_HUB_PREVIEW_CLASS);
        ONCE.call_once(|| unsafe {
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(hub_preview_wnd_proc),
                hInstance: hinst,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
        unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(hinst),
                None,
            )
            .ok()
        }
    }
    
    unsafe extern "system" fn hub_preview_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
    
    // ─────────────────────────────────────────────────────────────────────────────
    // 5. 单元测试
    // ─────────────────────────────────────────────────────────────────────────────
    
}
#[cfg(feature = "windows-pal")]
pub use win_impl::{HubEventOutcome, LayoutHubManager, OpenHubRequest, notify_host_hub_sync};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_and_delete_custom_layout_preserve_builtin_templates() {
        let mut cfg = WindowKitConfig::default();
        let initial_len = cfg.snap_zones.layouts.len();
        let new_id = duplicate_layout_in_config("template_focus", &mut cfg, WindowKitLanguage::ZhCN)
            .expect("dup");
        assert_eq!(cfg.snap_zones.layouts.len(), initial_len + 1);
        let dup = cfg.find_layout(&new_id).expect("find dup");
        assert!(!dup.built_in);
        assert_eq!(dup.layout_type, ZoneLayoutType::Canvas);
        assert!(!dup.zones.is_empty());

        // 内置模板严禁被删除
        assert!(!delete_custom_layout_in_config("template_columns", &mut cfg));
        // 自定义副本可删除
        assert!(delete_custom_layout_in_config(&new_id, &mut cfg));
        assert_eq!(cfg.snap_zones.layouts.len(), initial_len);
    }

    #[test]
    fn commit_layout_draft_resolves_hotkey_digit_conflicts_and_orientation_defaults() {
        let mut cfg = WindowKitConfig::default();
        let id1 =
            duplicate_layout_in_config("template_columns", &mut cfg, WindowKitLanguage::DeDE)
                .unwrap();
        let id2 =
            duplicate_layout_in_config("template_rows", &mut cfg, WindowKitLanguage::JaJP).unwrap();
        assert_eq!(cfg.find_layout(&id1).unwrap().name, "Spalten (Kopie)");
        assert_eq!(cfg.find_layout(&id2).unwrap().name, "行 (コピー)");

        let mut d1 = cfg.find_layout(&id1).unwrap().clone();
        d1.hotkey_digit = Some(3);
        commit_layout_draft(&id1, d1, true, false, &mut cfg);
        assert_eq!(cfg.find_layout(&id1).unwrap().hotkey_digit, Some(3));
        assert!(cfg.find_layout(&id1).unwrap().default_horizontal);

        // 将 id2 也设为快捷键 3 -> id1 的 3 自动清除避免冲突
        let mut d2 = cfg.find_layout(&id2).unwrap().clone();
        d2.hotkey_digit = Some(3);
        commit_layout_draft(&id2, d2, false, true, &mut cfg);
        assert_eq!(cfg.find_layout(&id1).unwrap().hotkey_digit, None);
        assert_eq!(cfg.find_layout(&id2).unwrap().hotkey_digit, Some(3));
        assert!(cfg.find_layout(&id2).unwrap().default_vertical);
    }
}
