//! 对话框丝带浮条、轻量划词翻译浮窗、文件占用扫描窗、屏幕取窗探测器与 QuickLook 宿主 (`overlays/dialog_and_tools.rs`)。
//!
//! 安全与合规红线：
//! - **Rule-R8 零钩子**：`ScreenWindowPicker` 采用透明顶层捕鼠窗 + Win32 `WindowFromPoint` / `ChildWindowFromPointEx`，
//!   绝不安装任何 `WH_KEYBOARD_LL` / `WH_MOUSE_LL` 低级钩子；
//! - **Rule-H1**：文件扫描使用 `t3k_overlays::scan_target_locks_via_restart_manager`（按需加载 `rstrtmgr.dll`），
//!   Shell 菜单/对话框等操作一律经 IPC 委托 P4 `Tools3000_Worker.exe`；
//! - **QuickLook**：强制经过 `t3k_overlays::resolve_preview_payload_from_probe` 与 `SANDBOXED_HTML_CSP_HEADER`，
//!   并维护实时视频播放状态以响应 P1 `("quicklook", "videoState")` 双向 RPC 查询。

use std::sync::{Mutex, OnceLock};

use serde_json::json;
use t3k_dialog::{DialogMode, ScreenRect as DialogScreenRect, compute_safe_ribbon_placement};
use t3k_graphics::{RectF, RectI};
use t3k_overlays::{
    FileLockScanResult, LanguagePair, QuickLookLayout, QuickLookPreviewPayload,
    QuickLookWindowRectSpec, QuickTranslatePopup, QuickTranslatePopupState,
    SANDBOXED_HTML_CSP_HEADER, resolve_preview_payload_from_probe,
    scan_target_locks_via_restart_manager,
};
use t3k_system::safe_path::SafePathProbeResult;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CWP_SKIPDISABLED, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT, ChildWindowFromPointEx,
    DefWindowProcW, GA_ROOT, GetAncestor, GetCursorPos, GetWindowRect, IDC_ARROW, IDC_CROSS,
    IDC_HAND, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WindowFromPoint,
};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    color_to_d2d, draw_themed_card_d2d, draw_themed_text_d2d, ensure_layered_popup_window,
    hide_native_window, make_backdrop_query, present_layered_d2d_window,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_DIALOG_RIBBON: &str = "Tools3000_DialogRibbonOverlay";
pub const CLASS_QUICK_TRANSLATE: &str = "Tools3000_QuickTranslatePopupWindow";
pub const CLASS_FILE_LOCKSMITH: &str = "Tools3000_FileLocksmithWindow";
pub const CLASS_WINDOW_PICKER: &str = "Tools3000_ScreenWindowPicker";
pub const CLASS_QUICKLOOK_NATIVE: &str = "Tools3000_QuickLookNativeHost";

/// 1. 文件对话框快捷丝带悬浮条 (`Tools3000_DialogRibbonOverlay`)。
#[derive(Debug, Clone, Default)]
pub struct DialogRibbonOverlay {
    pub visible: bool,
    pub target_dialog_hwnd: usize,
    pub ribbon_rect: RectI,
    pub mode: DialogMode,
    pub hwnd_raw: usize,
}

impl DialogRibbonOverlay {
    pub fn attach_and_show(
        &mut self,
        dialog_hwnd: usize,
        dialog_rect: RectI,
        work_area: RectI,
        mode: DialogMode,
        ribbon_position: &str,
    ) {
        let ribbon_w = (dialog_rect.width() - 120).max(240);
        let ribbon_h = 36;
        let placement = compute_safe_ribbon_placement(
            DialogScreenRect::new(
                dialog_rect.left,
                dialog_rect.top,
                dialog_rect.right,
                dialog_rect.bottom,
            ),
            DialogScreenRect::new(work_area.left, work_area.top, work_area.right, work_area.bottom),
            1.0,
            ribbon_w,
            ribbon_h,
            ribbon_position,
        );
        let eff_w = placement.max_available_width.clamp(120, ribbon_w);
        self.ribbon_rect =
            RectI::new(placement.x, placement.y, placement.x + eff_w, placement.y + ribbon_h);
        self.target_dialog_hwnd = dialog_hwnd;
        self.mode = mode;
        self.visible = true;
        let _ = self.render_ribbon();
    }

    fn render_ribbon(&mut self) -> Result<(), String> {
        let rect = self.ribbon_rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_DIALOG_RIBBON,
            "Tools3000 Dialog Ribbon",
            Some(dialog_ribbon_wnd_proc),
            IDC_HAND,
            rect,
            false,
            true,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let mode_lbl = format!("Quick Jump ({:?})", self.mode);
        present_layered_d2d_window(
            "dialog_ribbon_overlay",
            hwnd,
            rect,
            8,
            248,
            true,
            Some(&bq),
            |gfx, rt, palette, style| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                draw_themed_card_d2d(rt, w, h, 8.0, palette, style);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &mode_lbl,
                    RectF::new(12.0, 2.0, w - 12.0, h - 2.0),
                    palette.primary_text,
                    12.0,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
            },
        )
    }

    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            hide_native_window("dialog_ribbon_overlay", self.hwnd_raw);
        }
    }
}

/// 2. 轻量划词翻译结果浮窗 (`Tools3000_QuickTranslatePopupWindow`)。
#[derive(Debug, Clone)]
pub struct QuickTranslatePopupWindow {
    pub state: QuickTranslatePopupState,
    pub pinned: bool,
    pub source_text: String,
    pub translated_text: String,
    pub lang_pair: LanguagePair,
    pub rect: RectI,
    pub hwnd_raw: usize,
}

impl Default for QuickTranslatePopupWindow {
    fn default() -> Self {
        Self {
            state: QuickTranslatePopupState::Hidden,
            pinned: false,
            source_text: String::new(),
            translated_text: String::new(),
            lang_pair: LanguagePair {
                source_lang: "auto".to_string(),
                target_lang: "zh-CN".to_string(),
            },
            rect: RectI::new(200, 200, 560, 400),
            hwnd_raw: 0,
        }
    }
}

impl QuickTranslatePopupWindow {
    pub fn show_at_cursor(&mut self, raw_text: &str, cursor_pt: (i32, i32), work_area: RectI) {
        self.source_text = QuickTranslatePopup::sanitize_and_trim_input(raw_text, 4000);
        self.state = QuickTranslatePopupState::Loading;
        self.rect = QuickTranslatePopup::compute_popup_placement(cursor_pt, 360, 210, work_area);
        let _ = self.render_popup();
    }

    pub fn apply_translation(&mut self, translated: impl Into<String>) {
        self.translated_text = translated.into();
        self.state = QuickTranslatePopupState::Ready;
        let _ = self.render_popup();
    }

    fn render_popup(&mut self) -> Result<(), String> {
        let rect = self.rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_QUICK_TRANSLATE,
            "Tools3000 Quick Translate",
            Some(quick_translate_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            true,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let title = format!("{} -> {}", self.lang_pair.source_lang, self.lang_pair.target_lang);
        let body = if self.translated_text.is_empty() {
            format!("Translating: {}", self.source_text)
        } else {
            self.translated_text.clone()
        };
        present_layered_d2d_window(
            "quick_translate_popup",
            hwnd,
            rect,
            10,
            250,
            true,
            Some(&bq),
            |gfx, rt, palette, style| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                draw_themed_card_d2d(rt, w, h, 10.0, palette, style);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &title,
                    RectF::new(14.0, 10.0, w - 56.0, 32.0),
                    palette.accent,
                    12.0,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    "X",
                    RectF::new(w - 40.0, 10.0, w - 12.0, 32.0),
                    palette.primary_text,
                    12.5,
                    TextWeight::Bold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                );
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &body,
                    RectF::new(14.0, 40.0, w - 14.0, h - 14.0),
                    palette.primary_text,
                    12.5,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Near,
                );
            },
        )
    }

    pub fn toggle_pin(&mut self) {
        self.pinned = !self.pinned;
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
    }

    pub fn hide(&mut self) {
        if self.pinned {
            return;
        }
        if self.state != QuickTranslatePopupState::Hidden {
            self.state = QuickTranslatePopupState::Hidden;
            hide_native_window("quick_translate_popup", self.hwnd_raw);
        }
    }

    pub fn force_hide(&mut self) {
        self.pinned = false;
        if self.state != QuickTranslatePopupState::Hidden {
            self.state = QuickTranslatePopupState::Hidden;
            hide_native_window("quick_translate_popup", self.hwnd_raw);
        }
    }
}

/// 3. 文件占用扫描与解锁面板 (`Tools3000_FileLocksmithWindow`)。
#[derive(Debug, Clone, Default)]
pub struct FileLocksmithWindow {
    pub visible: bool,
    pub target_paths: Vec<String>,
    pub scan_result: FileLockScanResult,
    pub rect: RectI,
    pub hwnd_raw: usize,
}

impl FileLocksmithWindow {
    pub fn open_and_scan(&mut self, target_path: &str) {
        self.target_paths = vec![target_path.to_string()];
        self.scan_result = scan_target_locks_via_restart_manager(target_path);
        self.rect = RectI::new(220, 160, 740, 560);
        self.visible = true;
        let _ = self.render_window();
    }

    fn render_window(&mut self) -> Result<(), String> {
        let rect = self.rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_FILE_LOCKSMITH,
            "Tools3000 File Locksmith",
            Some(file_locksmith_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            false,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let lock_count = self.scan_result.processes.len();
        let path_lbl = self
            .target_paths
            .first()
            .cloned()
            .unwrap_or_else(|| String::from("(none)"));
        let lines: Vec<String> = self
            .scan_result
            .processes
            .iter()
            .take(10)
            .map(|p| format!("PID {} - {}", p.pid, p.exe_name))
            .collect();
        present_layered_d2d_window(
            "file_locksmith_window",
            hwnd,
            rect,
            10,
            252,
            false,
            Some(&bq),
            |gfx, rt, palette, style| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                draw_themed_card_d2d(rt, w, h, 10.0, palette, style);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &format!("File Locksmith ({lock_count} locks): {path_lbl}"),
                    RectF::new(16.0, 12.0, w - 64.0, 40.0),
                    palette.accent,
                    13.0,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    "Close",
                    RectF::new(w - 64.0, 12.0, w - 14.0, 40.0),
                    palette.primary_text,
                    12.0,
                    TextWeight::SemiBold,
                    TextAlign::Trailing,
                    TextParaAlign::Center,
                );
                for (i, line) in lines.iter().enumerate() {
                    let y = 48.0 + (i as f32) * 28.0;
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        line,
                        RectF::new(16.0, y, w - 16.0, y + 26.0),
                        palette.primary_text,
                        12.0,
                        TextWeight::Medium,
                        TextAlign::Leading,
                        TextParaAlign::Center,
                    );
                }
            },
        )
    }

    pub fn close(&mut self) {
        if self.visible {
            self.visible = false;
            hide_native_window("file_locksmith_window", self.hwnd_raw);
        }
    }
}

/// 4. 屏幕吸管/取窗探测器 (`Tools3000_ScreenWindowPicker`) — 0 低级钩子，纯 `WindowFromPoint` + 高亮框。
#[derive(Debug, Clone, Default)]
pub struct ScreenWindowPicker {
    pub active: bool,
    pub virtual_rect: RectI,
    pub hovered_hwnd: usize,
    pub hovered_rect: RectI,
    pub hwnd_raw: usize,
}

impl ScreenWindowPicker {
    pub fn start(&mut self, virtual_rect: RectI) {
        self.active = true;
        self.hovered_hwnd = 0;
        self.virtual_rect = RectI::new(
            virtual_rect.left,
            virtual_rect.top,
            virtual_rect.left + (virtual_rect.width() - 1).max(320),
            virtual_rect.top + (virtual_rect.height() - 1).max(240),
        );
        self.hovered_rect = self.virtual_rect;
        let _ = self.render_picker();
    }

    fn render_picker(&mut self) -> Result<(), String> {
        let rect = self.virtual_rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_WINDOW_PICKER,
            "Tools3000 Window Picker",
            Some(window_picker_wnd_proc),
            IDC_CROSS,
            rect,
            false,
            false,
            true,
            0,
        )?;
        let hov = self.hovered_rect;
        present_layered_d2d_window(
            "screen_window_picker",
            hwnd,
            rect,
            0,
            245,
            false,
            None,
            |gfx, rt, palette, _| {
                if let Ok(br) =
                    unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                {
                    let lx = (hov.left - rect.left) as f32;
                    let ty = (hov.top - rect.top) as f32;
                    let rx = (hov.right - rect.left) as f32;
                    let by = (hov.bottom - rect.top) as f32;
                    unsafe {
                        rt.DrawRectangle(&rect_f(lx, ty, rx, by), &br, 3.0, None);
                    }
                }
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    "Click target window to pick | Esc cancel",
                    RectF::new(16.0, 14.0, 360.0, 44.0),
                    palette.primary_text,
                    12.5,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
            },
        )
    }

    /// 根据光标屏坐标命中物理桌面根窗与子控件边界（**0 `WH_MOUSE_LL` / `WH_KEYBOARD_LL`**）。
    pub fn probe_window_at_point(&mut self, pt: POINT, resolve_root: bool) -> Option<RectI> {
        let hwnd = unsafe { WindowFromPoint(pt) };
        if hwnd.0.is_null() || hwnd.0 as usize == self.hwnd_raw {
            return None;
        }
        let target = if resolve_root {
            let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
            if !root.0.is_null() { root } else { hwnd }
        } else {
            let child = unsafe {
                ChildWindowFromPointEx(
                    hwnd,
                    pt,
                    CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT,
                )
            };
            if !child.0.is_null() { child } else { hwnd }
        };
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(target, &mut rc) }.is_err() {
            return None;
        }
        let rect = RectI::new(rc.left, rc.top, rc.right, rc.bottom);
        self.hovered_hwnd = target.0 as usize;
        self.hovered_rect = rect;
        Some(rect)
    }

    pub fn cancel_or_finish(&mut self) {
        if self.active {
            self.active = false;
            hide_native_window("screen_window_picker", self.hwnd_raw);
        }
    }
}

/// 5. QuickLook 极速预览原生宿主 (`Tools3000_QuickLookNativeHost`)。
#[derive(Debug, Clone, Default)]
pub struct QuickLookNativeHost {
    pub visible: bool,
    pub current_path: String,
    pub payload: Option<QuickLookPreviewPayload>,
    pub window_spec: Option<QuickLookWindowRectSpec>,
    pub sandbox_csp_header: String,
    pub video_playing: bool,
    pub video_position_ms: u64,
    pub video_duration_ms: u64,
    pub video_muted: bool,
    pub hwnd_raw: usize,
}

impl QuickLookNativeHost {
    pub fn open_from_safe_probe(
        &mut self,
        path: &str,
        probe: &SafePathProbeResult,
        work_area: RectI,
        content_w: i32,
        content_h: i32,
    ) {
        let payload = resolve_preview_payload_from_probe(path, probe, false);
        let spec = QuickLookLayout::compute_window_rect(
            work_area,
            1.0,
            &payload.file_type,
            content_w,
            content_h,
            payload.cloud_placeholder || payload.network_unavailable,
            None,
        );
        self.sandbox_csp_header = SANDBOXED_HTML_CSP_HEADER.to_string();
        self.current_path = path.to_string();
        self.window_spec = Some(spec);
        self.payload = Some(payload);
        self.visible = true;
        let _ = self.render_quicklook();
    }

    fn render_quicklook(&mut self) -> Result<(), String> {
        let Some(spec) = self.window_spec else {
            return Ok(());
        };
        let rect = RectI::new(spec.x, spec.y, spec.x + spec.width.max(240), spec.y + spec.height.max(180));
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_QUICKLOOK_NATIVE,
            "Tools3000 QuickLook",
            Some(quicklook_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            false,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let title = self
            .payload
            .as_ref()
            .map(|p| format!("QuickLook: {}", p.name))
            .unwrap_or_else(|| "QuickLook".to_string());
        let state_txt = if self.video_duration_ms > 0 {
            format!(
                "{} | {}/{} ms | muted={}",
                if self.video_playing { "Playing" } else { "Paused" },
                self.video_position_ms,
                self.video_duration_ms,
                self.video_muted
            )
        } else {
            self.payload
                .as_ref()
                .map(|p| format!("Type: {:?}", p.file_type))
                .unwrap_or_default()
        };
        present_layered_d2d_window(
            "quicklook_native_host",
            hwnd,
            rect,
            10,
            252,
            false,
            Some(&bq),
            |gfx, rt, palette, style| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                draw_themed_card_d2d(rt, w, h, 10.0, palette, style);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &title,
                    RectF::new(16.0, 12.0, w - 64.0, 42.0),
                    palette.primary_text,
                    13.0,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &state_txt,
                    RectF::new(16.0, 48.0, w - 16.0, h - 16.0),
                    palette.secondary_text,
                    12.0,
                    TextWeight::Medium,
                    TextAlign::Center,
                    TextParaAlign::Center,
                );
            },
        )
    }

    pub fn set_video_playing(&mut self, playing: bool) {
        self.video_playing = playing;
        if self.visible {
            let _ = self.render_quicklook();
        }
    }

    pub fn apply_video_control(&mut self, action: &str, payload: &serde_json::Value) {
        match action {
            "play" => self.video_playing = true,
            "pause" => self.video_playing = false,
            "toggle" => self.video_playing = !self.video_playing,
            "mute" => self.video_muted = true,
            "unmute" => self.video_muted = false,
            "toggleMute" => self.video_muted = !self.video_muted,
            "seek" => {
                if let Some(pos) = payload.get("positionMs").and_then(|v| v.as_u64()) {
                    self.video_position_ms = pos.min(self.video_duration_ms.max(pos));
                }
            }
            _ => {
                if let Some(p) = payload.get("playing").and_then(|v| v.as_bool()) {
                    self.video_playing = p;
                }
                if let Some(m) = payload.get("muted").and_then(|v| v.as_bool()) {
                    self.video_muted = m;
                }
                if let Some(pos) = payload.get("positionMs").and_then(|v| v.as_u64()) {
                    self.video_position_ms = pos.min(self.video_duration_ms.max(pos));
                }
            }
        }
        if self.visible {
            let _ = self.render_quicklook();
        }
    }

    pub fn video_state_json(&self) -> serde_json::Value {
        json!({
            "ok": true,
            "playing": self.video_playing,
            "positionMs": self.video_position_ms,
            "durationMs": self.video_duration_ms,
            "muted": self.video_muted
        })
    }

    /// Rule-H1：同目录系统右键菜单或外部打开委托 P4 `Tools3000_Worker.exe`。
    pub fn request_worker_shell_open(&self, path: &str) -> u64 {
        OverlayIpcClient::global().delegate_to_worker(
            "shell-menu",
            "openDefault",
            json!({ "path": path }),
            |_| {},
        )
    }

    pub fn close(&mut self) {
        if self.visible {
            self.visible = false;
            self.video_playing = false;
            hide_native_window("quicklook_native_host", self.hwnd_raw);
        }
    }
}

static DIALOG_RIBBON: OnceLock<Mutex<DialogRibbonOverlay>> = OnceLock::new();
static QUICK_TRANSLATE: OnceLock<Mutex<QuickTranslatePopupWindow>> = OnceLock::new();
static FILE_LOCKSMITH: OnceLock<Mutex<FileLocksmithWindow>> = OnceLock::new();
static WINDOW_PICKER: OnceLock<Mutex<ScreenWindowPicker>> = OnceLock::new();
static QUICKLOOK_HOST: OnceLock<Mutex<QuickLookNativeHost>> = OnceLock::new();

pub fn global_dialog_ribbon() -> &'static Mutex<DialogRibbonOverlay> {
    DIALOG_RIBBON.get_or_init(|| Mutex::new(DialogRibbonOverlay::default()))
}

pub fn global_quick_translate_popup() -> &'static Mutex<QuickTranslatePopupWindow> {
    QUICK_TRANSLATE.get_or_init(|| Mutex::new(QuickTranslatePopupWindow::default()))
}

pub fn global_file_locksmith() -> &'static Mutex<FileLocksmithWindow> {
    FILE_LOCKSMITH.get_or_init(|| Mutex::new(FileLocksmithWindow::default()))
}

pub fn global_screen_window_picker() -> &'static Mutex<ScreenWindowPicker> {
    WINDOW_PICKER.get_or_init(|| Mutex::new(ScreenWindowPicker::default()))
}

pub fn global_quicklook_host() -> &'static Mutex<QuickLookNativeHost> {
    QUICKLOOK_HOST.get_or_init(|| Mutex::new(QuickLookNativeHost::default()))
}

unsafe extern "system" fn dialog_ribbon_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE || (msg == WM_KEYDOWN && wparam.0 as u16 == VK_ESCAPE.0) {
        if let Ok(mut g) = global_dialog_ribbon().lock() {
            g.hide();
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn quick_translate_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Ok(mut g) = global_quick_translate_popup().lock()
                && y <= 36
                && x >= g.rect.width() - 48
            {
                g.force_hide();
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                g.force_hide();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                g.force_hide();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn file_locksmith_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Ok(mut g) = global_file_locksmith().lock()
                && y <= 44
                && x >= g.rect.width() - 72
            {
                g.close();
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_file_locksmith().lock() {
                g.close();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_file_locksmith().lock() {
                g.close();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn window_picker_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            if let Ok(mut g) = global_screen_window_picker().lock()
                && g.active
                && g.probe_window_at_point(pt, true).is_some()
            {
                let _ = g.render_picker();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let picked = if let Ok(mut g) = global_screen_window_picker().lock() {
                let h = g.hovered_hwnd;
                let r = g.hovered_rect;
                g.cancel_or_finish();
                Some((h, r))
            } else {
                None
            };
            if let Some((h, r)) = picked && OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "window.picked",
                    json!({
                        "hwnd": h,
                        "rect": { "x": r.left, "y": r.top, "width": r.width(), "height": r.height() }
                    }),
                );
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                g.cancel_or_finish();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                g.cancel_or_finish();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn quicklook_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            if let Ok(g) = global_quicklook_host().lock()
                && let Some(spec) = g.window_spec
                && x >= spec.width - 160
                && !g.current_path.is_empty()
            {
                let _ = g.request_worker_shell_open(&g.current_path);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_quicklook_host().lock() {
                g.close();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_quicklook_host().lock() {
                g.close();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_system::safe_path::{PathMediaClass, ProbeStatus};

    #[test]
    fn quick_translate_and_quicklook_cloud_placeholder_never_block() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut qt = QuickTranslatePopupWindow::default();
        qt.show_at_cursor("  Hello\r\nWorld  ", (1880, 1020), RectI::new(0, 0, 1920, 1040));
        assert_eq!(qt.source_text, "Hello\nWorld");
        assert!(qt.rect.right <= 1920 - QuickTranslatePopup::WORK_AREA_MARGIN_PX);

        let mut ql = QuickLookNativeHost::default();
        let probe = SafePathProbeResult {
            status: ProbeStatus::CloudPlaceholderBlocked,
            attributes: 0,
            media_class: PathMediaClass::LocalFixed,
            resolved_path: r"C:\OneDrive\design.png".to_string(),
            is_directory: false,
            is_cloud_placeholder: true,
            from_circuit_breaker: false,
            used_elevated_unc_fallback: false,
            win32_error: 0,
            file_size: 4096,
        };
        ql.open_from_safe_probe(
            r"C:\OneDrive\design.png",
            &probe,
            RectI::new(0, 0, 1920, 1040),
            1200,
            800,
        );
        assert!(ql.visible);
        assert!(ql.payload.as_ref().is_some_and(|p| p.cloud_placeholder));
        assert_eq!(ql.sandbox_csp_header, SANDBOXED_HTML_CSP_HEADER);
        ql.close();
        crate::native_win::destroy_native_window("quick_translate_popup", &mut qt.hwnd_raw);
        crate::native_win::destroy_native_window("quicklook_native_host", &mut ql.hwnd_raw);
    }
}
