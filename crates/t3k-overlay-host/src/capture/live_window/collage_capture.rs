//! 截图阶段多区拼图连续捕获与 8 键毛玻璃迷你栏 (`collage_capture.rs`)。
//!
//! 1:1 对照 `main:src/capture/{CaptureCollage.h, CaptureCollageInput.cpp, CaptureCollageRenderer.cpp}`：
//! - 支持 `Ctrl + 选区外左键拖拽` 或「更多工具 -> 多区拼图」启动，连续框选 1..24 个区域；
//! - 严格逐区独立裁剪（绝不读取区域之间的私有屏幕像素），实时校验 `<= 24` 块、`<= 32767px` 与 `<= 32MP`；
//! - 实时绘制暗场挖空 + 序号角标 `1..24` + 底部 8 键微晶玻璃胶囊栏（方向 / 撤回 / 工作台 Space / 贴图 / 保存 / Esc / 复制完成 / 快捷键说明）；
//! - 零原生 Unicode Emoji，所有图标与标签均严格对齐 16 语种与 5 档微晶表面材质。

use t3k_capture_grab::OverlayModeKind;
use t3k_graphics::{
    ButtonPillState, ColorF, FloatingOverlayStyle, GlassBackdropContext, GlassPanelStyle, ImageBuf,
    MonitorWorkArea, PixelFormat, PointF, RectF, RectI, SurfaceMaterial, ThemePalette,
    draw_button_pill, draw_glass_panel, draw_separator,
};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::native_win::{
    TextDrawOptions, color_to_d2d, crop_image_buf, draw_themed_text_with_options_d2d,
    rect_f_to_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

/// 最大允许捕获区域数量（1:1 对照 `CaptureCollage::MaxRegions`）。
pub const COLLAGE_MAX_REGIONS: usize = 24;
/// 最大允许拼接画布总像素数（32MP，1:1 对照 `CaptureCollage::MaxPixels`）。
pub const COLLAGE_MAX_PIXELS: i64 = 32 * 1024 * 1024;
/// 最大允许单边尺寸（D2D/GDI 安全上限）。
pub const COLLAGE_MAX_EDGE: i64 = 32767;

/// 多区拼图按钮触发后的高层结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollageActionOutcome {
    /// 无须宿主动作（仅重绘）
    Redraw,
    /// 退出拼图模式并回到/取消覆盖层
    CancelOverlay,
    /// 拼接后复制到剪贴板并退出覆盖层
    CopyComposed,
    /// 拼接后快速保存并退出覆盖层
    QuickSaveComposed,
    /// 拼接后弹出另存为并退出覆盖层
    SaveAsComposed,
    /// 拼接后直接生成贴图并退出覆盖层
    PinComposed,
    /// 将所有独立区域切片送入完整拼图工作台 (`CollageEditorWindow`)
    OpenCollageStudio,
}

/// 截图阶段多区拼图捕获状态机（1:1 复刻 `main:CaptureCollage`）。
#[derive(Debug, Clone)]
pub struct CaptureCollageState {
    pub enabled: bool,
    pub ctrl_held: bool,
    pub horizontal: bool,
    pub dragging: bool,
    pub rejected: bool,
    pub show_shortcut_tip: bool,
    /// 全部已捕获区域（与 `virtual_bounds` 一致的屏幕物理坐标）。
    pub regions: Vec<RectI>,
    pub start: (i32, i32),
    pub end: (i32, i32),
    /// 8 键屏幕命中框：0=方向, 1=撤回, 2=保存, 3=Esc取消, 4=复制完成, 5=更多快捷键, 6=工作台(Space), 7=贴图。
    pub buttons: [RectF; 8],
    pub bar_rect: RectF,
    pub hover: i32,
    pub pressed: i32,
}

impl Default for CaptureCollageState {
    fn default() -> Self {
        Self {
            enabled: true,
            ctrl_held: false,
            horizontal: false,
            dragging: false,
            rejected: false,
            show_shortcut_tip: false,
            regions: Vec::new(),
            start: (0, 0),
            end: (0, 0),
            buttons: [RectF::default(); 8],
            bar_rect: RectF::default(),
            hover: -1,
            pressed: -1,
        }
    }
}

impl CaptureCollageState {
    #[inline]
    pub fn active(&self) -> bool {
        !self.regions.is_empty()
    }

    pub fn reset(&mut self) {
        self.ctrl_held = false;
        self.horizontal = false;
        self.dragging = false;
        self.rejected = false;
        self.show_shortcut_tip = false;
        self.regions.clear();
        self.start = (0, 0);
        self.end = (0, 0);
        self.buttons = [RectF::default(); 8];
        self.bar_rect = RectF::default();
        self.hover = -1;
        self.pressed = -1;
    }

    /// 规范化当前正在拖拽的草稿矩形（并钳制到 `bounds` 内）。
    pub fn draft(&self, bounds: RectI) -> RectI {
        let l = self.start.0.min(self.end.0).max(bounds.left);
        let t = self.start.1.min(self.end.1).max(bounds.top);
        let r = self.start.0.max(self.end.0).min(bounds.right);
        let b = self.start.1.max(self.end.1).min(bounds.bottom);
        RectI::new(l, t, r, b)
    }

    /// 命中测试 8 颗按钮（拖拽期间工具栏隐藏，恒返回 -1）。
    pub fn hit(&self, pt: (i32, i32)) -> i32 {
        if self.dragging {
            return -1;
        }
        let p = PointF::new(pt.0 as f32, pt.1 as f32);
        for (idx, rc) in self.buttons.iter().enumerate() {
            if rc.is_valid() && rc.contains_point(p) {
                return idx as i32;
            }
        }
        -1
    }

    /// 计算当前所有区域按指定方向拼接后的输出尺寸（含 24 块 / 32767 单边 / 32MP 安全校验）。
    pub fn output_size(&self, bounds: RectI, horizontal: bool) -> Option<(u32, u32)> {
        if self.regions.is_empty() || self.regions.len() > COLLAGE_MAX_REGIONS {
            return None;
        }
        let mut width: i64 = 0;
        let mut height: i64 = 0;
        for r in &self.regions {
            let rw = r.width() as i64;
            let rh = r.height() as i64;
            if rw < 2
                || rh < 2
                || r.left < bounds.left
                || r.top < bounds.top
                || r.right > bounds.right
                || r.bottom > bounds.bottom
            {
                return None;
            }
            if horizontal {
                width += rw;
                height = height.max(rh);
            } else {
                width = width.max(rw);
                height += rh;
            }
            if width > COLLAGE_MAX_EDGE
                || height > COLLAGE_MAX_EDGE
                || width.saturating_mul(height) > COLLAGE_MAX_PIXELS
            {
                return None;
            }
        }
        Some((width as u32, height as u32))
    }

    /// 以已有选区作为第 1 块启动拼图采集（可选携带立即开始的下一区拖拽起点）。
    pub fn start_with_first_region(
        &mut self,
        first_sel: RectI,
        drag_origin: Option<(i32, i32)>,
        bounds: RectI,
    ) -> bool {
        let clipped = clip_rect_to_bounds(first_sel, bounds);
        if clipped.width() < 2 || clipped.height() < 2 {
            return false;
        }
        self.reset();
        self.enabled = true;
        self.regions.push(clipped);
        if let Some(origin) = drag_origin {
            self.start = origin;
            self.end = origin;
            self.dragging = true;
        }
        true
    }

    /// 结束当前拖拽并尝试追加新区域；若超 24 块或超 32MP 则拒绝并置 `rejected = true`。
    pub fn finish_drag(&mut self, bounds: RectI) {
        self.dragging = false;
        let rect = self.draft(bounds);
        if rect.width() >= 2 && rect.height() >= 2 {
            self.regions.push(rect);
            self.rejected = self.output_size(bounds, self.horizontal).is_none();
            if self.rejected {
                self.regions.pop();
            }
        }
    }

    /// 撤回当前拖拽或上一块区域；少于 2 块时退出多区模式（1:1 对照 `CaptureCollage::undo`）。
    pub fn undo(&mut self) {
        if self.dragging {
            self.dragging = false;
        } else if !self.regions.is_empty() {
            self.regions.pop();
        }
        self.rejected = false;
        if self.regions.len() < 2 {
            self.regions.clear();
        }
    }

    /// 逐区从冻屏底图中安全提取独立切片（严禁读区域间隙）。
    pub fn extract_region_crops(&self, frozen: &ImageBuf, bounds: RectI) -> Vec<ImageBuf> {
        let mut crops = Vec::with_capacity(self.regions.len());
        for r in &self.regions {
            let clipped = clip_rect_to_bounds(*r, bounds);
            if clipped.width() < 2 || clipped.height() < 2 {
                continue;
            }
            let rel = RectI::new(
                clipped.left - bounds.left,
                clipped.top - bounds.top,
                clipped.right - bounds.left,
                clipped.bottom - bounds.top,
            );
            if let Some(crop) = crop_image_buf(frozen, rel) {
                crops.push(crop);
            }
        }
        crops
    }

    /// 按当前方向（横向居中对齐 / 纵向居中对齐）将 `>= 2` 个区域无损拼接为单张 BGRA 图像。
    pub fn compose_regions(&self, frozen: &ImageBuf, bounds: RectI) -> Option<ImageBuf> {
        if self.regions.len() < 2 {
            return None;
        }
        let (out_w, out_h) = self.output_size(bounds, self.horizontal)?;
        let crops = self.extract_region_crops(frozen, bounds);
        if crops.len() < 2 {
            return None;
        }
        let mut canvas = ImageBuf::new_zeroed(out_w, out_h, PixelFormat::Bgra8Straight)?;
        // 纯白底色填充对齐边距（1:1 对照 main: cv::Scalar::all(255)）
        for px in canvas.as_bytes_mut().as_chunks_mut::<4>().0 {
            px[0] = 255;
            px[1] = 255;
            px[2] = 255;
            px[3] = 255;
        }
        let mut offset: u32 = 0;
        for crop in &crops {
            let straight = crop.convert_to(PixelFormat::Bgra8Straight);
            let cw = straight.width();
            let ch = straight.height();
            let (dst_x, dst_y) = if self.horizontal {
                (offset, (out_h.saturating_sub(ch)) / 2)
            } else {
                ((out_w.saturating_sub(cw)) / 2, offset)
            };
            for row in 0..ch {
                let ty = dst_y + row;
                if ty >= out_h {
                    break;
                }
                let src_row = straight.row(row);
                let dst_row = canvas.row_mut(ty);
                let copy_w = cw.min(out_w.saturating_sub(dst_x)) as usize;
                let dst_off = (dst_x as usize) * 4;
                dst_row[dst_off..dst_off + copy_w * 4].copy_from_slice(&src_row[..copy_w * 4]);
            }
            offset += if self.horizontal { cw } else { ch };
        }
        Some(canvas)
    }
}

#[inline]
fn clip_rect_to_bounds(r: RectI, bounds: RectI) -> RectI {
    RectI::new(
        r.left.max(bounds.left),
        r.top.max(bounds.top),
        r.right.min(bounds.right),
        r.bottom.min(bounds.bottom),
    )
}

/// 判断当前覆盖层状态是否允许通过 `Ctrl + 选区外左键拖拽` 开启多区拼图捕获。
pub fn can_start_collage_capture(ov: &CaptureOverlayMultiMonitor) -> bool {
    ov.active
        && ov.collage.enabled
        && !ov.collage.active()
        && ov.scene.mode == OverlayModeKind::Screenshot
        && !ov.scene.modeless_pin_edit
        && ov.active_tool.is_none()
        && ov.document.elements().is_empty()
        && ov.selector.selection.is_some()
        && !ov.active_popup.is_open()
}

/// 处理拼图捕获态的按钮动作索引（0..=7）。
pub fn perform_collage_button(
    ov: &mut CaptureOverlayMultiMonitor,
    btn_id: i32,
) -> CollageActionOutcome {
    let c = &mut ov.collage;
    match btn_id {
        0 => {
            // 切换横/纵方向（若方向切换导致超 32MP 则拒绝并保持原方向）
            let next_h = !c.horizontal;
            if c.output_size(ov.virtual_bounds, next_h).is_some() {
                c.horizontal = next_h;
                c.rejected = false;
            } else {
                c.rejected = true;
            }
            CollageActionOutcome::Redraw
        }
        1 => {
            c.undo();
            CollageActionOutcome::Redraw
        }
        2 => {
            if c.regions.len() >= 2 {
                CollageActionOutcome::SaveAsComposed
            } else {
                CollageActionOutcome::Redraw
            }
        }
        3 => {
            c.reset();
            CollageActionOutcome::CancelOverlay
        }
        4 => {
            if c.regions.len() >= 2 {
                CollageActionOutcome::CopyComposed
            } else {
                CollageActionOutcome::Redraw
            }
        }
        5 => {
            c.show_shortcut_tip = !c.show_shortcut_tip;
            CollageActionOutcome::Redraw
        }
        6 => {
            if !c.regions.is_empty() {
                CollageActionOutcome::OpenCollageStudio
            } else {
                CollageActionOutcome::Redraw
            }
        }
        7 => {
            if c.regions.len() >= 2 {
                CollageActionOutcome::PinComposed
            } else {
                CollageActionOutcome::Redraw
            }
        }
        _ => CollageActionOutcome::Redraw,
    }
}

/// 路由拼图捕获态键盘按键（1:1 对照 `main:CaptureCollageInput.cpp`）。
pub fn handle_collage_key_down(
    ov: &mut CaptureOverlayMultiMonitor,
    vk: u16,
    ctrl: bool,
) -> CollageActionOutcome {
    if !ov.collage.active() {
        return CollageActionOutcome::Redraw;
    }
    const VK_ESC: u16 = 0x1B;
    const VK_SPACE: u16 = 0x20;
    const VK_RETURN: u16 = 0x0D;
    const VK_BACK: u16 = 0x08;
    const VK_TAB: u16 = 0x09;

    if vk == VK_ESC {
        ov.collage.dragging = false;
        ov.collage.pressed = -1;
        return perform_collage_button(ov, 3);
    }
    if ov.collage.dragging || ov.collage.pressed >= 0 {
        return CollageActionOutcome::Redraw;
    }
    match vk {
        VK_SPACE if !ctrl => perform_collage_button(ov, 6),
        VK_RETURN => perform_collage_button(ov, 4),
        VK_TAB => perform_collage_button(ov, 0),
        VK_BACK => perform_collage_button(ov, 1),
        0x5A if ctrl => perform_collage_button(ov, 1), // Ctrl+Z
        0x43 if ctrl => perform_collage_button(ov, 4), // Ctrl+C
        0x53 if ctrl => perform_collage_button(ov, 2), // Ctrl+S
        0x50 => perform_collage_button(ov, 7),         // P 贴图
        0x48 => perform_collage_button(ov, 0),         // H 切换横纵方向
        _ => CollageActionOutcome::Redraw,
    }
}

/// 尝试将当前窗口消息路由给多区拼图捕获状态机（含 `Ctrl+选区外拖拽` 入口与活跃态全消息接管）。
pub fn try_handle_collage_window_msg(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    pt_screen: Option<(i32, i32)>,
) -> Option<CollageActionOutcome> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_CANCELMODE, WM_CAPTURECHANGED, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SYSKEYDOWN,
    };

    let ctrl_down = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0 };
    // 严格遵守零锁内 Win32 派发铁律：先在锁内更新状态并记录 capture_op，释锁后再调用 SetCapture / ReleaseCapture。
    let (outcome, capture_op) = {
        let mut g = if msg == WM_CAPTURECHANGED {
            match CaptureOverlayMultiMonitor::global().try_lock() {
                Ok(g) => g,
                Err(_) => return None,
            }
        } else {
            match CaptureOverlayMultiMonitor::global().lock() {
                Ok(g) => g,
                Err(_) => return None,
            }
        };
        if !g.active {
            return None;
        }

        // 入口：未激活拼图时，已有选区且用户在选区外按住 Ctrl + 左键按下 -> 自动启动多区拼图采集！
        if !g.collage.active() {
            if msg == WM_LBUTTONDOWN
                && ctrl_down
                && let Some(pt) = pt_screen
                && can_start_collage_capture(&g)
                && let Some(sel) =
                    crate::capture::live_window::input_handler::current_selection_rect(&g)
            {
                let in_sel = pt.0 >= sel.left
                    && pt.0 <= sel.right
                    && pt.1 >= sel.top
                    && pt.1 <= sel.bottom;
                let vb = g.virtual_bounds;
                if !in_sel && g.collage.start_with_first_region(sel, Some(pt), vb) {
                    g.close_all_popups(false);
                    (Some(CollageActionOutcome::Redraw), Some(true))
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            }
        } else {
            let bounds = g.virtual_bounds;
            match msg {
                WM_MOUSEMOVE => {
                    if let Some(pt) = pt_screen {
                        g.cursor_pos = pt;
                        g.scene.current_cursor = pt;
                        if g.collage.dragging {
                            g.collage.end = pt;
                        } else {
                            let next_hover = g.collage.hit(pt);
                            if next_hover != g.collage.hover {
                                g.collage.hover = next_hover;
                            }
                        }
                    }
                    (Some(CollageActionOutcome::Redraw), None)
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                    let mut want_cap = None;
                    if let Some(pt) = pt_screen {
                        g.collage.pressed = g.collage.hit(pt);
                        if g.collage.pressed < 0 {
                            g.collage.start = pt;
                            g.collage.end = pt;
                            g.collage.dragging = true;
                            g.collage.rejected = false;
                        }
                        want_cap = Some(true);
                    }
                    (Some(CollageActionOutcome::Redraw), want_cap)
                }
                WM_LBUTTONUP => {
                    let pressed = g.collage.pressed;
                    g.collage.pressed = -1;
                    let mut out = CollageActionOutcome::Redraw;
                    if let Some(pt) = pt_screen {
                        if g.collage.dragging {
                            g.collage.end = pt;
                            g.collage.finish_drag(bounds);
                        }
                        if pressed >= 0 && g.collage.hit(pt) == pressed {
                            out = perform_collage_button(&mut g, pressed);
                        }
                    }
                    // 松手后脱锁释放鼠标捕获，避免阻塞外部切窗或同步 WM_CAPTURECHANGED 抢清状态
                    (Some(out), Some(false))
                }
                WM_RBUTTONUP => {
                    let out = if !g.collage.dragging && g.collage.pressed < 0 {
                        if let Some(pt) = pt_screen
                            && g.collage.hit(pt) == 2
                            && g.collage.regions.len() >= 2
                        {
                            CollageActionOutcome::QuickSaveComposed
                        } else {
                            perform_collage_button(&mut g, 1)
                        }
                    } else {
                        CollageActionOutcome::Redraw
                    };
                    (Some(out), None)
                }
                WM_CAPTURECHANGED | WM_CANCELMODE => {
                    if msg == WM_CAPTURECHANGED && (lparam.0 as usize) == (hwnd.0 as usize) {
                        (Some(CollageActionOutcome::Redraw), None)
                    } else {
                        g.collage.pressed = -1;
                        if g.collage.dragging {
                            g.collage.undo();
                        }
                        let cap_op = if msg == WM_CANCELMODE { Some(false) } else { None };
                        (Some(CollageActionOutcome::Redraw), cap_op)
                    }
                }
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    let vk = wparam.0 as u16;
                    (Some(handle_collage_key_down(&mut g, vk, ctrl_down)), None)
                }
                _ => (None, None),
            }
        }
    };
    match capture_op {
        Some(true) => unsafe {
            let _ = SetCapture(hwnd);
        },
        Some(false) => unsafe {
            let _ = ReleaseCapture();
        },
        None => {}
    }
    outcome
}

/// 执行拼图捕获动作结果（导出拼接图、打开拼图工作台、直接贴图或退出覆盖层）。
///
/// 严格遵循 P4 `shell-dialog` 进程外隔离红线（零进程内 `comdlg32` 调用），支持 PNG/JPG/WebP/BMP、
/// 配置命名模板与质量参数，并在复制/保存完成后弹出本地化完成 Toast。
pub fn execute_collage_outcome(
    _hwnd: windows::Win32::Foundation::HWND,
    outcome: CollageActionOutcome,
) {
    use serde_json::json;

    use crate::capture::collage_editor::export::{
        CaptureExportConfig, emit_overlay_completion_toast, encode_image_for_path_with_quality,
        filter_index_for_format, format_capture_export_filename, normalize_capture_format,
        resolve_save_path_with_extension, save_dialog_filters_json, save_image_with_export_config,
    };
    use crate::capture::live_window::{
        close_capture_overlay_with_reason, render_capture_overlay_frame,
    };
    use crate::capture::pin_windows::create_pin_from_image;
    use crate::ipc_client::OverlayIpcClient;
    use crate::native_win::{now_epoch_ms, write_image_to_clipboard_dib};

    let extract_composed_and_anchor = || {
        CaptureOverlayMultiMonitor::global()
            .lock()
            .ok()
            .map(|mut g| {
                let _ = crate::capture::live_window::gpu_freeze::ensure_capture_frozen_cpu_materialized(&mut g);
                let img = g
                    .frozen_canvas
                    .as_deref()
                    .and_then(|fc| g.collage.compose_regions(fc, g.virtual_bounds));
                let anchor = g
                    .collage
                    .regions
                    .first()
                    .copied()
                    .unwrap_or(g.virtual_bounds);
                (img, anchor)
            })
            .unwrap_or((None, RectI::new(200, 140, 600, 440)))
    };

    match outcome {
        CollageActionOutcome::Redraw => {
            render_capture_overlay_frame();
        }
        CollageActionOutcome::CancelOverlay => {
            close_capture_overlay_with_reason("cancel");
        }
        CollageActionOutcome::CopyComposed => {
            let (img, anchor) = extract_composed_and_anchor();
            close_capture_overlay_with_reason("commit");
            if let Some(img) = img
                && write_image_to_clipboard_dib(&img)
            {
                // 纯复制拼接图不落盘也不发无 path 旁路事件，放行 P1 WM_CLIPBOARDUPDATE 自然入库
                let msg = OverlayI18n::global()
                    .tr("拼图已复制到剪贴板", "Collage copied to clipboard");
                emit_overlay_completion_toast(&msg, anchor);
            }
        }
        CollageActionOutcome::QuickSaveComposed => {
            let (img, anchor) = extract_composed_and_anchor();
            close_capture_overlay_with_reason("commit");
            if let Some(img) = img {
                let cfg = CaptureExportConfig::load_current();
                if save_image_with_export_config(&img, &cfg, "Tools3000_Collage").is_ok() {
                    let msg = OverlayI18n::global().tr("拼图已保存", "Collage saved");
                    emit_overlay_completion_toast(&msg, anchor);
                }
            }
        }
        CollageActionOutcome::SaveAsComposed => {
            let (img, anchor) = extract_composed_and_anchor();
            close_capture_overlay_with_reason("commit");
            if let Some(img) = img {
                let cfg = CaptureExportConfig::load_current();
                let ext = normalize_capture_format(&cfg.format);
                let def_name = format_capture_export_filename(
                    &cfg.save_as_filename_template,
                    "Tools3000_Collage",
                    &ext,
                    img.width(),
                    img.height(),
                    None,
                );
                let init_filter_idx = filter_index_for_format(&ext);
                let quality = cfg.quality;
                let client = OverlayIpcClient::global();
                if client.has_pipe_session() && !cfg!(test) {
                    let _ = client.delegate_to_worker(
                        "shell-dialog",
                        "saveFile",
                        json!({
                            "mode": "saveFile",
                            "defaultFileName": def_name,
                            "defaultExtension": ext,
                            "initialDirectory": cfg.save_dir.display().to_string(),
                            "initialFilterIndex": init_filter_idx,
                            "filters": save_dialog_filters_json()
                        }),
                        move |resp| {
                            let accepted = resp
                                .get("accepted")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            if !accepted {
                                return;
                            }
                            let filter_idx = resp
                                .get("selectedFilterIndex")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(u64::from(init_filter_idx)) as u32;
                            if let Some(path_str) =
                                resp.get("selectedPath").and_then(|v| v.as_str())
                                && !path_str.trim().is_empty()
                            {
                                let target = resolve_save_path_with_extension(path_str, filter_idx);
                                if let Ok(bytes) =
                                    encode_image_for_path_with_quality(&img, &target, quality)
                                    && t3k_system::fs_atomic::atomic_write_bytes(
                                        &target, &bytes, false,
                                    )
                                    .is_ok()
                                {
                                    let msg =
                                        OverlayI18n::global().tr("拼图已保存", "Collage saved");
                                    emit_overlay_completion_toast(&msg, anchor);
                                }
                            }
                        },
                    );
                } else if save_image_with_export_config(&img, &cfg, "Tools3000_Collage").is_ok() {
                    let msg = OverlayI18n::global().tr("拼图已保存", "Collage saved");
                    emit_overlay_completion_toast(&msg, anchor);
                }
            }
        }
        CollageActionOutcome::PinComposed => {
            let (img, pin_rc) = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .map(|mut g| {
                    let _ = crate::capture::live_window::gpu_freeze::ensure_capture_frozen_cpu_materialized(&mut g);
                    let img = g
                        .frozen_canvas
                        .as_deref()
                        .and_then(|fc| g.collage.compose_regions(fc, g.virtual_bounds));
                    let anchor = g
                        .collage
                        .regions
                        .first()
                        .copied()
                        .unwrap_or_else(|| RectI::new(200, 140, 600, 440));
                    (img, anchor)
                })
                .unwrap_or((None, RectI::new(200, 140, 600, 440)));
            close_capture_overlay_with_reason("commit");
            if let Some(img) = img {
                let rc = RectI::new(
                    pin_rc.left,
                    pin_rc.top,
                    pin_rc.left + img.width() as i32,
                    pin_rc.top + img.height() as i32,
                );
                let _ = create_pin_from_image(
                    None,
                    img,
                    rc,
                    String::new(),
                    format!("collage_{}", now_epoch_ms()),
                    true,
                );
            }
        }
        CollageActionOutcome::OpenCollageStudio => {
            let (crops, mode) = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .map(|mut g| {
                    let _ = crate::capture::live_window::gpu_freeze::ensure_capture_frozen_cpu_materialized(&mut g);
                    let imgs = g
                        .frozen_canvas
                        .as_deref()
                        .map(|fc| g.collage.extract_region_crops(fc, g.virtual_bounds))
                        .unwrap_or_default();
                    let m = if g.collage.horizontal {
                        t3k_capture_scroll::CollageLayoutMode::Horizontal
                    } else {
                        t3k_capture_scroll::CollageLayoutMode::Vertical
                    };
                    (imgs, m)
                })
                .unwrap_or((Vec::new(), t3k_capture_scroll::CollageLayoutMode::Vertical));
            close_capture_overlay_with_reason("commit");
            if !crops.is_empty() {
                crate::capture::collage_editor::open_collage_editor_unlocked(crops, mode);
            }
        }
    }
}

/// D2D 渲染多区拼图捕获覆盖层：暗场遮罩、各区域实景透出、1..24 序号角标与底部 8 键毛玻璃胶囊栏。
#[allow(clippy::too_many_arguments)]
pub fn draw_collage_capture_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    bounds: RectI,
    frozen: Option<&ImageBuf>,
    collage: &mut CaptureCollageState,
    anchor_rect: RectF,
    mon: MonitorWorkArea,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    material: SurfaceMaterial,
    backdrop: Option<&GlassBackdropContext>,
    caps: &t3k_system::RuntimeCapabilitiesSnapshot,
) {
    let scale = mon.dpi_scale.clamp(1.0, 5.0);
    let to_local = |r: RectF| {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };
    let surface_rc = RectF::from_xywh(0.0, 0.0, bounds.width() as f32, bounds.height() as f32);

    // 1. GPU 预烘焙暗化底图一次性绘制（0 全屏实时 50% Alpha 混合开销，失败时自动回退）
    if !crate::capture::live_window::popover_widgets::draw_cached_dimmed_backdrop_with_hole_opt_d2d(
        gfx,
        rt,
        frozen,
        surface_rc.width(),
        surface_rc.height(),
        None,
        0.0,
        0.50,
        None,
    ) {
        crate::capture::live_window::popover_widgets::draw_cached_frozen_canvas_opt_d2d(
            rt, frozen, surface_rc,
        );
        if let Ok(dim) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.50)), None)
        } {
            unsafe {
                rt.FillRectangle(&rect_f_to_d2d(surface_rc), &dim);
            }
        }
    }

    // 2. 逐个高亮透出已捕获区域与当前拖拽草稿区（仅按 local_rc 精准局部直采，彻底消灭 N+1 次全屏重绘与 PushClip）
    let border_br = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }.ok();
    let has_frozen =
        frozen.is_some() || crate::capture::live_window::gpu_freeze::has_active_gpu_frozen();
    let reveal_rect = |r: RectI| {
        let clipped = clip_rect_to_bounds(r, bounds);
        if clipped.width() < 2 || clipped.height() < 2 {
            return;
        }
        let local_rc = RectF::new(
            (clipped.left - bounds.left) as f32,
            (clipped.top - bounds.top) as f32,
            (clipped.right - bounds.left) as f32,
            (clipped.bottom - bounds.top) as f32,
        );
        if has_frozen {
            crate::capture::live_window::popover_widgets::draw_cached_frozen_subrect_opt_d2d(
                rt, frozen, local_rc, local_rc, true,
            );
        }
        if let Some(ref br) = border_br {
            unsafe {
                rt.DrawRectangle(&rect_f_to_d2d(local_rc), br, 1.0 * scale, None);
            }
        }
    };

    for &r in &collage.regions {
        reveal_rect(r);
    }
    if collage.dragging {
        reveal_rect(collage.draft(bounds));
    }

    // 3. 每个区域左上角 1..24 序号微晶徽章（复用单只画刷，1:1 对齐 main 曜石微晶底 + 纯白字号）
    let badge_bg_br = unsafe {
        rt.CreateSolidColorBrush(
            &color_to_d2d(t3k_graphics::CaptureHudPalette::LOUPE_INFO_BG),
            None,
        )
    }
    .ok();
    for (idx, r) in collage.regions.iter().enumerate() {
        let bx = (r.left - bounds.left) as f32 + 4.0 * scale;
        let by = (r.top - bounds.top) as f32 + 4.0 * scale;
        let badge_rc = RectF::from_xywh(bx, by, 24.0 * scale, 22.0 * scale);
        if let Some(ref bg_br) = badge_bg_br {
            unsafe {
                rt.FillRoundedRectangle(
                    &rounded_rect(rect_f_to_d2d(badge_rc), 6.0 * scale),
                    bg_br,
                );
            }
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &format!("{}", idx + 1),
            badge_rc,
            t3k_graphics::CaptureHudPalette::LOUPE_PRIMARY_TEXT,
            (12.0 * scale).max(11.8),
            TextWeight::Bold,
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ..Default::default()
            },
        );
    }

    // 拖拽期间隐藏底部 8 键操作栏防遮挡视线
    if collage.dragging {
        collage.buttons = [RectF::default(); 8];
        collage.bar_rect = RectF::default();
        return;
    }

    // 4. 底部 8 键微晶玻璃胶囊操作条（严格零 Emoji，顺序 1:1 对照 main: {0, 1, 6, 7, 2, 3, 4, 5}）
    let i18n = OverlayI18n::global();
    let labels: [String; 8] = [
        if collage.horizontal {
            i18n.tr("横向 [Tab]", "Horiz [Tab]")
        } else {
            i18n.tr("纵向 [Tab]", "Vert [Tab]")
        },
        i18n.tr("撤销", "Undo"),
        i18n.tr("保存", "Save"),
        "Esc".to_string(),
        i18n.tr("完成复制", "Copy"),
        "...".to_string(),
        i18n.tr("工作台 (Space)", "Studio (Space)"),
        i18n.tr("贴图", "Pin"),
    ];
    const ORDER: [usize; 8] = [0, 1, 6, 7, 2, 3, 4, 5];
    let mut edges = [0.0f32; 9];
    edges[0] = 122.0;
    for (slot, &id) in ORDER.iter().enumerate() {
        let min_w: f32 = match id {
            5 => 36.0,
            6 => 104.0,
            0 => 78.0,
            4 => 74.0,
            _ => 56.0,
        };
        let est_w = 18.0
            + labels[id]
                .chars()
                .map(|c| if c.is_ascii() { 7.6 } else { 12.6 })
                .sum::<f32>();
        edges[slot + 1] = edges[slot] + min_w.max(est_w);
    }
    let total_units = edges[8] + 8.0;
    let vp = mon.bounds;
    let unit = scale.min(((vp.width() - 16.0).max(200.0)) / total_units);
    let bar_w = total_units * unit;
    let bar_h = 42.0 * unit;
    let raw_x = if anchor_rect.is_valid() {
        anchor_rect.left
    } else {
        vp.left + (vp.width() - bar_w) * 0.5
    };
    let raw_y = if anchor_rect.is_valid() {
        anchor_rect.top
    } else {
        vp.bottom - bar_h - 32.0 * unit
    };
    let bar_x = raw_x.clamp(vp.left + 8.0 * unit, (vp.right - bar_w - 8.0 * unit).max(vp.left));
    let bar_y = raw_y.clamp(vp.top + 8.0 * unit, (vp.bottom - bar_h - 8.0 * unit).max(vp.top));
    let bar_screen = RectF::from_xywh(bar_x, bar_y, bar_w, bar_h);
    collage.bar_rect = bar_screen;
    let bar_local = to_local(bar_screen);

    let panel_style =
        GlassPanelStyle::from_capabilities(palette.is_dark, unit, floating_style, material, caps);
    draw_glass_panel(
        rt,
        bar_local,
        11.0 * unit,
        &panel_style,
        palette,
        backdrop,
        caps.transparency_enabled,
    );

    // 左侧状态文字（未满 2 块提示拖选下一块；超限显示 ! 24 / 32 MP；就绪显示 W x H）
    let status = if collage.rejected {
        "! 24 / 32 MP".to_string()
    } else if collage.regions.len() == 1 {
        i18n.tr("拖选下一块", "Drag next area")
    } else if let Some((ow, oh)) = collage.output_size(bounds, collage.horizontal) {
        format!("{ow} x {oh}")
    } else {
        "! 24 / 32 MP".to_string()
    };
    let bar_font_px = (12.0 * unit).max(11.8);
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &status,
        RectF::from_xywh(bar_local.left + 8.0 * unit, bar_local.top, 110.0 * unit, bar_h),
        if collage.rejected {
            palette.danger_text
        } else {
            palette.primary_text
        },
        bar_font_px,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );
    draw_separator(
        rt,
        bar_local.left + 120.0 * unit,
        bar_local.top + 10.0 * unit,
        bar_local.bottom - 10.0 * unit,
        1.0,
        palette.is_dark,
    );

    for (slot, &id) in ORDER.iter().enumerate() {
        let btn_screen = RectF::new(
            bar_x + edges[slot] * unit + 2.0 * unit,
            bar_y + 5.0 * unit,
            bar_x + edges[slot + 1] * unit - 2.0 * unit,
            bar_y + bar_h - 5.0 * unit,
        );
        collage.buttons[id] = btn_screen;
        let btn_local = to_local(btn_screen);
        let disabled = collage.regions.len() < 2 && matches!(id, 2 | 4 | 7);
        let is_hovered = !disabled && collage.hover == id as i32;
        let is_pressed = !disabled && collage.pressed == id as i32;
        let is_confirm = id == 4 && !disabled;
        let is_danger = id == 3 && !disabled;
        let is_studio = id == 6;

        if !disabled {
            draw_button_pill(
                rt,
                btn_local,
                8.0 * unit,
                &ButtonPillState {
                    is_hovered: is_hovered || is_pressed,
                    is_active: is_studio || (is_pressed && !is_confirm && !is_danger),
                    is_danger,
                    is_confirm,
                    alpha: 1.0,
                },
                palette,
            );
        }

        let ink = if disabled {
            palette.muted_text.with_alpha(0.45)
        } else if is_confirm {
            palette.on_accent
        } else if is_danger && (is_hovered || is_pressed) {
            palette.danger_text
        } else if is_studio {
            palette.accent_text
        } else {
            palette.primary_text
        };

        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &labels[id],
            btn_local,
            ink,
            bar_font_px,
            if is_confirm || is_studio {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            },
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ellipsis: true,
                ..Default::default()
            },
        );
    }

    // 按下「...」展开轻量快捷键提示条
    if collage.show_shortcut_tip {
        let tip = i18n.tr(
            "Space 工作台 | Tab 切方向 | Ctrl+Z/右键 撤销 | Enter 复制 | Ctrl+S 保存 | P 贴图 | Esc 退出",
            "Space Studio | Tab Axis | Ctrl+Z/R-Click Undo | Enter Copy | Ctrl+S Save | P Pin | Esc Exit",
        );
        let tip_w = (bar_w).max(460.0 * unit).min(vp.width() - 16.0 * unit);
        let tip_h = 28.0 * unit;
        let tip_y = if bar_y - tip_h - 6.0 * unit >= vp.top + 4.0 * unit {
            bar_y - tip_h - 6.0 * unit
        } else {
            bar_y + bar_h + 6.0 * unit
        };
        let tip_screen = RectF::from_xywh(
            bar_x.clamp(vp.left + 8.0 * unit, (vp.right - tip_w - 8.0 * unit).max(vp.left)),
            tip_y,
            tip_w,
            tip_h,
        );
        let tip_local = to_local(tip_screen);
        draw_glass_panel(
            rt,
            tip_local,
            8.0 * unit,
            &panel_style,
            palette,
            backdrop,
            caps.transparency_enabled,
        );
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &tip,
            tip_local,
            palette.secondary_text,
            bar_font_px,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ellipsis: true,
                ..Default::default()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collage_capture_validates_24_regions_32mp_limit_and_composes_without_gaps() {
        let bounds = RectI::new(0, 0, 200, 100);
        let mut frozen = ImageBuf::new_zeroed(200, 100, PixelFormat::Bgra8Straight).unwrap();
        // 左区 (10..30, 10..30) 填纯红，中间隐私间隙 (30..50) 填纯绿，右区 (50..80, 10..30) 填纯蓝
        for y in 10..30 {
            let row = frozen.row_mut(y);
            for x in 10..30 {
                let o = (x as usize) * 4;
                row[o] = 0;
                row[o + 1] = 0;
                row[o + 2] = 255;
                row[o + 3] = 255;
            }
            for x in 30..50 {
                let o = (x as usize) * 4;
                row[o] = 0;
                row[o + 1] = 255;
                row[o + 2] = 0;
                row[o + 3] = 255;
            }
            for x in 50..80 {
                let o = (x as usize) * 4;
                row[o] = 255;
                row[o + 1] = 0;
                row[o + 2] = 0;
                row[o + 3] = 255;
            }
        }

        let mut c = CaptureCollageState::default();
        assert!(c.start_with_first_region(RectI::new(10, 10, 30, 30), Some((50, 10)), bounds));
        c.end = (80, 30);
        c.finish_drag(bounds);
        assert_eq!(c.regions.len(), 2);
        assert!(!c.rejected);

        // 横向拼接尺寸 = 20 + 30 = 50 宽, 20 高，绝不包含中间的绿色像素
        c.horizontal = true;
        assert_eq!(c.output_size(bounds, true), Some((50, 20)));
        let composed = c.compose_regions(&frozen, bounds).expect("composed");
        assert_eq!((composed.width(), composed.height()), (50, 20));
        for px in composed.as_bytes().as_chunks::<4>().0 {
            assert_eq!(px[1], 0, "间隙绿色像素绝对不可渗入拼接图");
        }

        // 撤销一块后少于 2 块自动清空退出
        c.undo();
        assert!(!c.active());
    }

    #[test]
    fn collage_capture_rejects_25th_region_and_oversized_32mp_canvas() {
        let bounds = RectI::new(0, 0, 10000, 10000);
        let mut c = CaptureCollageState::default();
        assert!(c.start_with_first_region(RectI::new(0, 0, 10, 10), None, bounds));
        for i in 1..COLLAGE_MAX_REGIONS {
            c.start = (i as i32 * 20, 0);
            c.end = (i as i32 * 20 + 10, 10);
            c.finish_drag(bounds);
            assert!(!c.rejected);
        }
        assert_eq!(c.regions.len(), COLLAGE_MAX_REGIONS);
        // 第 25 块必须被拒绝
        c.start = (600, 0);
        c.end = (610, 10);
        c.finish_drag(bounds);
        assert!(c.rejected);
        assert_eq!(c.regions.len(), COLLAGE_MAX_REGIONS);

        // 32MP 校验：两块 6000x3000 纵向拼接 = 6000x6000 = 36MP > 32MP 必须拒绝
        c.reset();
        assert!(c.start_with_first_region(RectI::new(0, 0, 6000, 3000), None, bounds));
        c.start = (0, 3000);
        c.end = (6000, 6000);
        c.finish_drag(bounds);
        assert!(c.rejected);
        assert_eq!(c.regions.len(), 1);
    }
}
