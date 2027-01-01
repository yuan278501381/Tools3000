//! Issue `#555` 游离于贴图池的独立原地无痕结果浮层协调器与 0ms 升格为常驻贴图 DIP 回调契约（SSOT）。
//!
//! 职责：
//! 1. 维护完全独立于常驻贴图池的无痕浮层实例表（绝不混入贴图池，不触发贴图隐藏/分组/全部关闭）；
//! 2. 完整接入 `TransientClosePolicy`（继承贴图双击/中键关闭策略，防右键误关）；
//! 3. 提供四周 6 DIP 外沿边框拖窗纯几何判定 (`should_start_window_drag_at`)；
//! 4. 通过严格 DIP 回调 `TransientOverlayCallbacks` 支持 0ms 无缝升格为常驻贴图或转入工作台，
//!    升格成功后自动销毁浮层、零二次识别、零二次翻译。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::policy::geometry::{
    TransientCloseConfig, TransientClosePolicy, TransientDoubleClickOutcome,
    TransientMiddleClickOutcome, TransientShortcutBinding,
};
use crate::types::{
    FloatRect, OcrEngineSource, OcrImage, OcrPageExtraction, OcrQrResult, OcrResult, PixelRect,
};

/// 无痕浮窗四周可抓拖外沿边框带基准宽度（DIP，SSOT）。
pub const WINDOW_EDGE_DRAG_BAND_DIP: f32 = 6.0;

/// 无痕浮层工作模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransientOverlayMode {
    /// 截图翻译默认：原地无痕原位译图浮层。
    Translate,
    /// 可选 OCR 原地无痕划字浮层。
    Ocr,
}

/// 升格为常驻贴图或转入独立工作台时交付给调用方的完整零重算快照。
#[derive(Debug, Clone)]
pub struct PromotionSnapshot {
    pub source_image: OcrImage,
    pub screen_rect: PixelRect,
    pub ocr_lines: Vec<OcrResult>,
    pub qr_codes: Vec<OcrQrResult>,
    pub engine_sources: Vec<OcrEngineSource>,
    pub ocr_elapsed_ms: i64,
    pub translated_image: Option<OcrImage>,
    pub translated_text: String,
    pub target_lang: String,
    pub provider_used: String,
    pub showing_translation: bool,
}

/// 升格回调类型别名（DIP 倒置）。
pub type PromotionCallback = Box<dyn Fn(&PromotionSnapshot) -> bool + Send + Sync>;

/// 严格 DIP 回调表（`t3k-ocr` 绝不反向依赖贴图窗/截图主模块）。
#[derive(Default)]
pub struct TransientOverlayCallbacks {
    pub on_pin_to_desktop: Option<PromotionCallback>,
    pub on_open_in_workbench: Option<PromotionCallback>,
}

/// 创建无痕浮层的配置参数包。
pub struct CreateOverlayParams {
    pub source_image: OcrImage,
    pub screen_rect: PixelRect,
    pub mode: TransientOverlayMode,
    pub page: OcrPageExtraction,
    pub close_config: TransientCloseConfig,
    pub pin_shortcut: TransientShortcutBinding,
    pub callbacks: TransientOverlayCallbacks,
}

/// 浮窗边缘拖窗命中查询参数。
#[derive(Debug, Clone, Copy)]
pub struct WindowDragQuery {
    pub client_x: f32,
    pub client_y: f32,
    pub bar_rect: FloatRect,
    pub hit_any_bar_button: bool,
    pub hit_any_text_box: bool,
    pub client_w: f32,
    pub client_h: f32,
    pub edge_band_px: f32,
    pub image_rect: Option<FloatRect>,
}

/// 单个无痕浮层状态实例。
pub struct TransientOverlayInstance {
    pub id: u64,
    pub mode: TransientOverlayMode,
    pub screen_rect: PixelRect,
    pub source_image: OcrImage,
    pub ocr_lines: Vec<OcrResult>,
    pub qr_codes: Vec<OcrQrResult>,
    pub engine_sources: Vec<OcrEngineSource>,
    pub ocr_elapsed_ms: i64,
    pub translated_image: Option<OcrImage>,
    pub translated_text: String,
    pub target_lang: String,
    pub provider_used: String,
    pub showing_translation: bool,
    pub peeking_original: bool,
    pub zoom: f32,
    pub close_config: TransientCloseConfig,
    pub pin_shortcut: TransientShortcutBinding,
    pub callbacks: TransientOverlayCallbacks,
}

impl TransientOverlayInstance {
    #[inline]
    pub fn is_showing_translation(&self) -> bool {
        self.showing_translation && !self.peeking_original && self.translated_image.is_some()
    }

    pub fn inject_translation(
        &mut self,
        translated_image: OcrImage,
        translated_text: impl Into<String>,
        target_lang: impl Into<String>,
        provider_used: impl Into<String>,
    ) {
        self.translated_image = Some(translated_image);
        self.translated_text = translated_text.into();
        self.target_lang = target_lang.into();
        self.provider_used = provider_used.into();
        self.showing_translation = true;
    }

    pub fn toggle_translation_view(&mut self) {
        if self.translated_image.is_some() {
            self.showing_translation = !self.showing_translation;
            self.peeking_original = false;
        }
    }

    pub fn set_peek_original(&mut self, peeking: bool) {
        self.peeking_original = peeking;
    }

    pub fn build_promotion_snapshot(&self) -> PromotionSnapshot {
        PromotionSnapshot {
            source_image: self.source_image.clone(),
            screen_rect: self.screen_rect,
            ocr_lines: self.ocr_lines.clone(),
            qr_codes: self.qr_codes.clone(),
            engine_sources: self.engine_sources.clone(),
            ocr_elapsed_ms: self.ocr_elapsed_ms,
            translated_image: self.translated_image.clone(),
            translated_text: self.translated_text.clone(),
            target_lang: self.target_lang.clone(),
            provider_used: self.provider_used.clone(),
            showing_translation: self.is_showing_translation(),
        }
    }
}

/// 纯几何判定：客户区坐标是否应触发整浮窗拖动（0 Win32 副作用，SSOT）。
pub fn should_start_window_drag_at(q: &WindowDragQuery) -> bool {
    if q.hit_any_bar_button {
        return false;
    }
    if q.bar_rect.contains_point(q.client_x, q.client_y) {
        return true;
    }
    let band = q.edge_band_px.max(2.0);
    let on_window_edge = q.client_x <= band
        || q.client_y <= band
        || q.client_x >= q.client_w - band
        || q.client_y >= q.client_h - band;
    if on_window_edge {
        return true;
    }
    if let Some(img_rc) = q.image_rect
        && !img_rc.contains_point(q.client_x, q.client_y)
    {
        return true;
    }
    !q.hit_any_text_box
}

/// 无痕浮层鼠标事件裁决动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayInputAction {
    None,
    CopyOcrLine,
    ResetZoom,
    CloseOverlay,
    PromoteToPin,
}

/// 游离于贴图池的独立无痕原位结果浮层协调器（线程安全）。
#[derive(Default)]
pub struct TransientOverlayCoordinator {
    next_id: AtomicU64,
    instances: Mutex<HashMap<u64, Arc<Mutex<TransientOverlayInstance>>>>,
}

impl TransientOverlayCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    /// 创建并登记一个无痕浮层（绝不写入贴图池），返回唯一实例 ID。
    pub fn create_with_page(&self, params: CreateOverlayParams) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::AcqRel) + 1;
        let inst = TransientOverlayInstance {
            id,
            mode: params.mode,
            screen_rect: params.screen_rect,
            source_image: params.source_image,
            ocr_lines: params.page.lines,
            qr_codes: params.page.qr_codes,
            engine_sources: params.page.engine_sources,
            ocr_elapsed_ms: params.page.elapsed_ms,
            translated_image: None,
            translated_text: String::new(),
            target_lang: String::new(),
            provider_used: String::new(),
            showing_translation: false,
            peeking_original: false,
            zoom: 1.0,
            close_config: params.close_config,
            pin_shortcut: params.pin_shortcut,
            callbacks: params.callbacks,
        };
        if let Ok(mut map) = self.instances.lock() {
            map.insert(id, Arc::new(Mutex::new(inst)));
        }
        id
    }

    pub fn active_count(&self) -> usize {
        self.instances.lock().map(|m| m.len()).unwrap_or(0)
    }

    pub fn get(&self, id: u64) -> Option<Arc<Mutex<TransientOverlayInstance>>> {
        self.instances.lock().ok()?.get(&id).cloned()
    }

    pub fn close(&self, id: u64) -> bool {
        self.instances
            .lock()
            .ok()
            .and_then(|mut m| m.remove(&id))
            .is_some()
    }

    pub fn close_all(&self) {
        if let Ok(mut m) = self.instances.lock() {
            m.clear();
        }
    }

    /// 处理双击事件（遵循 `#555` 继承贴图关闭策略，关闭时自动从协调器销毁）。
    pub fn handle_double_click(
        &self,
        id: u64,
        hit_bar_area: bool,
        hit_image_area: bool,
        hit_ocr_line: bool,
    ) -> OverlayInputAction {
        let Some(arc) = self.get(id) else {
            return OverlayInputAction::None;
        };
        let outcome = {
            let Ok(guard) = arc.lock() else {
                return OverlayInputAction::None;
            };
            TransientClosePolicy::resolve_double_click_outcome(
                &guard.close_config,
                hit_bar_area,
                hit_image_area,
                guard.is_showing_translation(),
                hit_ocr_line,
            )
        };
        match outcome {
            TransientDoubleClickOutcome::CloseOverlay => {
                self.close(id);
                OverlayInputAction::CloseOverlay
            }
            TransientDoubleClickOutcome::CopyOcrLine => OverlayInputAction::CopyOcrLine,
            TransientDoubleClickOutcome::None => OverlayInputAction::None,
        }
    }

    /// 处理中键单击事件。
    pub fn handle_middle_click(&self, id: u64, hit_bar_area: bool) -> OverlayInputAction {
        let Some(arc) = self.get(id) else {
            return OverlayInputAction::None;
        };
        let outcome = {
            let Ok(mut guard) = arc.lock() else {
                return OverlayInputAction::None;
            };
            let out =
                TransientClosePolicy::resolve_middle_click_outcome(&guard.close_config, hit_bar_area);
            if out == TransientMiddleClickOutcome::ResetZoom {
                guard.zoom = 1.0;
            }
            out
        };
        match outcome {
            TransientMiddleClickOutcome::CloseOverlay => {
                self.close(id);
                OverlayInputAction::CloseOverlay
            }
            TransientMiddleClickOutcome::ResetZoom => OverlayInputAction::ResetZoom,
            TransientMiddleClickOutcome::None => OverlayInputAction::None,
        }
    }

    /// 处理右键单击事件（贴图启用双击/中键关闭时严禁误关）。
    pub fn handle_right_click(&self, id: u64, hit_bar_area: bool) -> OverlayInputAction {
        let Some(arc) = self.get(id) else {
            return OverlayInputAction::None;
        };
        let should_close = {
            let Ok(guard) = arc.lock() else {
                return OverlayInputAction::None;
            };
            TransientClosePolicy::should_close_on_right_click(&guard.close_config, hit_bar_area)
        };
        if should_close {
            self.close(id);
            OverlayInputAction::CloseOverlay
        } else {
            OverlayInputAction::None
        }
    }

    /// 0ms 无缝升格为常驻贴图（调用外部 DIP `on_pin_to_desktop`，返回 `true` 时自动销毁无痕浮层）。
    pub fn promote_to_pin(&self, id: u64) -> bool {
        let Some(arc) = self.get(id) else {
            return false;
        };
        let promoted = {
            let Ok(guard) = arc.lock() else {
                return false;
            };
            let snap = guard.build_promotion_snapshot();
            guard
                .callbacks
                .on_pin_to_desktop
                .as_ref()
                .is_some_and(|cb| cb(&snap))
        };
        if promoted {
            self.close(id);
        }
        promoted
    }

    /// 0ms 转入独立工作台（调用外部 DIP `on_open_in_workbench`，返回 `true` 时自动销毁无痕浮层）。
    pub fn open_in_workbench(&self, id: u64) -> bool {
        let Some(arc) = self.get(id) else {
            return false;
        };
        let opened = {
            let Ok(guard) = arc.lock() else {
                return false;
            };
            let snap = guard.build_promotion_snapshot();
            guard
                .callbacks
                .on_open_in_workbench
                .as_ref()
                .is_some_and(|cb| cb(&snap))
        };
        if opened {
            self.close(id);
        }
        opened
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::geometry::{TransientDoubleClickMode, TransientMiddleClickMode};
    use crate::types::OcrPixelFormat;

    #[test]
    fn issue_555_coordinator_promotes_via_dip_callback_and_auto_destroys_overlay() {
        let coord = TransientOverlayCoordinator::new();
        let captured = Arc::new(Mutex::new(None::<PromotionSnapshot>));
        let captured_clone = Arc::clone(&captured);

        let src = OcrImage::filled(120, 60, OcrPixelFormat::Bgr8, [250, 250, 250, 255]).unwrap();
        let page = OcrPageExtraction {
            lines: vec![OcrResult::new("Hello", 0.99, PixelRect::new(10, 10, 80, 20))],
            active_engine: "windows".into(),
            ..Default::default()
        };
        let id = coord.create_with_page(CreateOverlayParams {
            source_image: src.clone(),
            screen_rect: PixelRect::new(200, 150, 120, 60),
            mode: TransientOverlayMode::Translate,
            page,
            close_config: TransientCloseConfig {
                double_click_action: TransientDoubleClickMode::Close,
                middle_click_action: TransientMiddleClickMode::ResetScale,
            },
            pin_shortcut: TransientShortcutBinding::default(),
            callbacks: TransientOverlayCallbacks {
                on_pin_to_desktop: Some(Box::new(move |snap| {
                    *captured_clone.lock().unwrap() = Some(snap.clone());
                    true
                })),
                on_open_in_workbench: None,
            },
        });
        assert_eq!(coord.active_count(), 1);

        // 注入译图并验证 0ms 切换与右键防误关
        {
            let inst = coord.get(id).unwrap();
            let mut g = inst.lock().unwrap();
            g.inject_translation(src, "你好", "zh-CN", "index_translate");
            assert!(g.is_showing_translation());
        }
        assert_eq!(coord.handle_right_click(id, false), OverlayInputAction::None);
        assert_eq!(coord.active_count(), 1);

        // 0ms 升格为常驻贴图：DIP 回调收到完整快照且原无痕浮层自动销毁
        assert!(coord.promote_to_pin(id));
        assert_eq!(coord.active_count(), 0);
        let snap = captured.lock().unwrap().clone().expect("promotion snapshot");
        assert_eq!(snap.translated_text, "你好");
        assert_eq!(snap.ocr_lines.len(), 1);
        assert!(snap.showing_translation);
    }
}
