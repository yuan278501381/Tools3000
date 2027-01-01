//! 截图标注工具栏 / 9 分支 `ActiveCapturePopup` 强互斥状态机与 `FeatureModule` 注册中枢。
//!
//! 架构契约（对标 `1eb79530` 第 3 刀 + Layer 1 纯核心跨平台隔离）：
//! - `--no-default-features` 下仅保留纯核心状态机（0 `windows` 依赖）；
//! - `ActiveCapturePopup` 9 分支强互斥 enum：
//!   `None | ToolbarCustomizer | StylePopover | DropdownMenu | SliderPopup | SubmenuPopup | SizeMenuPopup | AspectRatioPopup | QrResultPopup`
//!   编译期彻底杜绝双浮层叠压与空壳残留；
//! - `for_each_active_popup_rect` 作为脏区提交与点击拦截的单一事实源 (SSOT)。

use serde::{Deserialize, Serialize};

#[cfg(feature = "graphics-pal")]
use t3k_graphics::{RectF, expand_rect_for_glass_shadow};

#[cfg(any(feature = "client", feature = "windows-pal"))]
use std::sync::{Arc, Mutex};
#[cfg(any(feature = "client", feature = "windows-pal"))]
use serde_json::{Value, json};
#[cfg(any(feature = "client", feature = "windows-pal"))]
use t3k_config::ConfigStore;
#[cfg(any(feature = "client", feature = "windows-pal"))]
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};

#[cfg(any(feature = "client", feature = "windows-pal"))]
use crate::constants::{CONFIG_KEEP_EDITABLE_LAYERS, CONFIG_MARKUP_ROOT, CONFIG_WATERMARK_ENABLED};
#[cfg(any(feature = "client", feature = "windows-pal"))]
use crate::preferences::{
    MarkupPreferences, is_global_watermark_enabled, set_global_watermark_enabled,
};
#[cfg(any(feature = "client", feature = "windows-pal"))]
use crate::sidecar::MarkupSidecarStore;
#[cfg(any(feature = "client", feature = "windows-pal"))]
use crate::types::MarkupTool;

/// 跨平台纯核心浮点矩形（Layer 1 零 `windows` / `t3k-graphics` 依赖，在 `graphics-pal` 下与 `RectF` 无损互转）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct PopupRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl PopupRect {
    #[inline]
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub fn is_valid(self) -> bool {
        self.left.is_finite()
            && self.top.is_finite()
            && self.right.is_finite()
            && self.bottom.is_finite()
            && self.right > self.left + 0.1
            && self.bottom > self.top + 0.1
    }

    #[inline]
    pub fn contains(self, x: f32, y: f32) -> bool {
        self.is_valid() && x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

#[cfg(feature = "graphics-pal")]
impl From<RectF> for PopupRect {
    #[inline]
    fn from(r: RectF) -> Self {
        Self::new(r.left, r.top, r.right, r.bottom)
    }
}

#[cfg(feature = "graphics-pal")]
impl From<PopupRect> for RectF {
    #[inline]
    fn from(r: PopupRect) -> Self {
        RectF::new(r.left, r.top, r.right, r.bottom)
    }
}

/// 样式专属微面板类型（兼容旧变体 + 1:1 覆盖 `main` 8 类专属微面板）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StylePopoverType {
    #[default]
    None,
    ShapeBorder,
    ShapeFill,
    TextColor,
    TextOutline,
    TextBoxBorder,
    TextBoxFill,
    EffectBrushStyle,
    EraserStyle,
    /// 向后兼容别名（映射至文字样式/箭头外观/美壳/序号）。
    TextStyle,
    ArrowAppearance,
    BeautyShell,
    NumberFormat,
}

/// 滑块弹出层类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SliderPopupType {
    #[default]
    None,
    StrokeWidth,
    CornerRadius,
    SelectionCornerRadius,
    TextFontSize,
    MosaicBlockSize,
    SpotlightDim,
    OutlineWidth,
}

/// 下拉菜单类型（1:1 覆盖 `main:CaptureDropdownMenu` 全部菜单与级联面板）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DropdownType {
    #[default]
    None,
    LineStyle,
    ArrowStyle,
    ShapeMode,
    NumberFormat,
    MagnifierCalloutStyle,
    TextFontFamily,
    TextStylePanel,
    ArrowAppearancePanel,
    BeautyShellStyle,
    BeautyShellMacTheme,
    BeautyShellBg,
    BeautyShellPadding,
    BeautyShellRadius,
    BeautyShellTornEdges,
    BeautyShellMinimalStyle,
    RecordScopePicker,
    RecordWindowPicker,
    RecordMonitorPicker,
    RecordFormat,
    RecordFps,
    RecordQuality,
    RecordClickEffect,
    RecordMoreSettings,
    RecordMicSource,
}

/// 二级工具组子菜单类型（1:1 覆盖线型 / 8 种箭头 / 起终点 10 种端点 + 兼容旧变体）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubmenuKind {
    #[default]
    None,
    LineStyle,
    ArrowStyle,
    StartCapStyle,
    EndCapStyle,
    Shapes,
    Privacy,
    TextTools,
    SaveOptions,
    ExportExtras,
}

/// 1) 工具栏自定义器弹窗负载。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ToolbarCustomizerPopupState {
    pub rect: PopupRect,
    pub dragging_item_id: Option<String>,
    pub scale: f32,
}

/// 2) 样式微面板弹窗负载。
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct StylePopoverPopupState {
    pub kind: StylePopoverType,
    pub rect: PopupRect,
}

/// 3) 下拉菜单弹窗负载（支持主列表 + 级联子列表）。
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct DropdownMenuPopupState {
    pub kind: DropdownType,
    pub rect: PopupRect,
    pub child_menu_rect: Option<PopupRect>,
}

/// 4) 滑块弹出层负载。
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SliderPopupState {
    pub kind: SliderPopupType,
    pub rect: PopupRect,
    pub value: f32,
}

/// 5) 工具组子菜单弹窗负载。
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SubmenuPopupState {
    pub kind: SubmenuKind,
    pub rect: PopupRect,
}

/// 6) 尺寸菜单弹窗负载。
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SizeMenuPopupState {
    pub rect: PopupRect,
    pub unit_dp: bool,
}

/// 7) 选区宽高比预设弹窗负载。
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct AspectRatioPopupState {
    pub rect: PopupRect,
    pub hovered_index: Option<usize>,
}

/// 8) 二维码识别结果弹窗负载。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct QrResultPopupState {
    pub rect: PopupRect,
    pub decoded_text: String,
    pub copied: bool,
}

/// `1eb79530` 截屏工具栏 9 分支强互斥弹出层状态机（SSOT）。
///
/// 编译器保证同一时刻最多只有 1 个交互弹层存在，彻底消除双弹层叠压与状态残留。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "popup", rename_all = "snake_case")]
pub enum ActiveCapturePopup {
    #[default]
    None,
    ToolbarCustomizer(ToolbarCustomizerPopupState),
    StylePopover(StylePopoverPopupState),
    DropdownMenu(DropdownMenuPopupState),
    SliderPopup(SliderPopupState),
    SubmenuPopup(SubmenuPopupState),
    SizeMenuPopup(SizeMenuPopupState),
    AspectRatioPopup(AspectRatioPopupState),
    QrResultPopup(QrResultPopupState),
}

impl ActiveCapturePopup {
    #[inline]
    pub const fn is_open(&self) -> bool {
        !matches!(self, Self::None)
    }

    #[inline]
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::ToolbarCustomizer(_) => "toolbar_customizer",
            Self::StylePopover(_) => "style_popover",
            Self::DropdownMenu(_) => "dropdown_menu",
            Self::SliderPopup(_) => "slider_popup",
            Self::SubmenuPopup(_) => "submenu_popup",
            Self::SizeMenuPopup(_) => "size_menu_popup",
            Self::AspectRatioPopup(_) => "aspect_ratio_popup",
            Self::QrResultPopup(_) => "qr_result_popup",
        }
    }

    /// 单一事实源 (SSOT)：遍历当前唯一活跃弹层的全部有效屏幕矩形（驱动点击穿透拦截与局部脏区提交）。
    pub fn for_each_active_popup_rect<F>(&self, mut emit: F)
    where
        F: FnMut(PopupRect),
    {
        let mut try_emit = |rc: PopupRect| {
            if rc.is_valid() {
                emit(rc);
            }
        };
        match self {
            Self::None => {}
            Self::ToolbarCustomizer(s) => try_emit(s.rect),
            Self::StylePopover(s) => try_emit(s.rect),
            Self::DropdownMenu(s) => {
                try_emit(s.rect);
                if let Some(child) = s.child_menu_rect {
                    try_emit(child);
                }
            }
            Self::SliderPopup(s) => try_emit(s.rect),
            Self::SubmenuPopup(s) => try_emit(s.rect),
            Self::SizeMenuPopup(s) => try_emit(s.rect),
            Self::AspectRatioPopup(s) => try_emit(s.rect),
            Self::QrResultPopup(s) => try_emit(s.rect),
        }
    }

    /// `graphics-pal` 适配入口：将活跃弹层按微晶玻璃投影外扩后交由渲染管线提交脏区。
    #[cfg(feature = "graphics-pal")]
    pub fn for_each_active_popup_dirty_rect<F>(&self, dpi_scale: f32, mut emit: F)
    where
        F: FnMut(RectF),
    {
        let scale = dpi_scale.clamp(1.0, 5.0);
        self.for_each_active_popup_rect(|rc| {
            emit(expand_rect_for_glass_shadow(rc.into(), scale));
        });
    }

    /// 点击穿透拦截判定（与脏区采集严格同源）。
    pub fn is_point_blocked(&self, x: f32, y: f32) -> bool {
        let mut blocked = false;
        self.for_each_active_popup_rect(|rc| {
            if !blocked && rc.contains(x, y) {
                blocked = true;
            }
        });
        blocked
    }
}

/// 工具栏与样式弹层互斥状态机。
#[derive(Debug, Clone)]
pub struct CaptureToolbarState {
    #[cfg(any(feature = "client", feature = "windows-pal"))]
    pub preferences: MarkupPreferences,
    pub active_popup: ActiveCapturePopup,
    pub beauty_shell_enabled: bool,
}

impl Default for CaptureToolbarState {
    fn default() -> Self {
        #[cfg(any(feature = "client", feature = "windows-pal"))]
        {
            Self::new(MarkupPreferences::default())
        }
        #[cfg(not(any(feature = "client", feature = "windows-pal")))]
        {
            Self::new_core()
        }
    }
}

impl CaptureToolbarState {
    /// 纯核心构造器（Layer 1 跨平台可用，0 `windows` 依赖）。
    pub fn new_core() -> Self {
        Self {
            #[cfg(any(feature = "client", feature = "windows-pal"))]
            preferences: MarkupPreferences::default(),
            active_popup: ActiveCapturePopup::None,
            beauty_shell_enabled: false,
        }
    }

    #[cfg(any(feature = "client", feature = "windows-pal"))]
    pub fn new(preferences: MarkupPreferences) -> Self {
        Self {
            preferences,
            active_popup: ActiveCapturePopup::None,
            beauty_shell_enabled: false,
        }
    }

    /// 切换标注工具（同时关闭所有悬停/弹出微面板并严格保持 `#551` 独立填充槽不串台）。
    #[cfg(any(feature = "client", feature = "windows-pal"))]
    pub fn select_tool(&mut self, tool: MarkupTool) {
        self.dismiss_all_popups();
        self.preferences.select_tool(tool);
    }

    #[inline]
    pub fn active_popover(&self) -> StylePopoverType {
        match &self.active_popup {
            ActiveCapturePopup::StylePopover(s) => s.kind,
            _ => StylePopoverType::None,
        }
    }

    #[inline]
    pub fn active_slider(&self) -> SliderPopupType {
        match &self.active_popup {
            ActiveCapturePopup::SliderPopup(s) => s.kind,
            _ => SliderPopupType::None,
        }
    }

    #[inline]
    pub fn active_dropdown(&self) -> DropdownType {
        match &self.active_popup {
            ActiveCapturePopup::DropdownMenu(s) => s.kind,
            _ => DropdownType::None,
        }
    }

    #[inline]
    pub fn is_customizer_open(&self) -> bool {
        matches!(self.active_popup, ActiveCapturePopup::ToolbarCustomizer(_))
    }

    /// 互斥打开/切换样式微面板（自动替换任意其他 8 类弹出层）。
    pub fn toggle_style_popover(&mut self, popover: StylePopoverType) {
        self.toggle_style_popover_with_rect(popover, PopupRect::default());
    }

    pub fn toggle_style_popover_with_rect(&mut self, popover: StylePopoverType, rect: PopupRect) {
        if popover == StylePopoverType::None || self.active_popover() == popover {
            self.active_popup = ActiveCapturePopup::None;
        } else {
            self.active_popup =
                ActiveCapturePopup::StylePopover(StylePopoverPopupState { kind: popover, rect });
        }
    }

    /// 互斥打开/切换无级滑块面板。
    pub fn toggle_slider_popup(&mut self, slider: SliderPopupType) {
        self.toggle_slider_popup_with_rect(slider, PopupRect::default(), 0.0);
    }

    pub fn toggle_slider_popup_with_rect(
        &mut self,
        slider: SliderPopupType,
        rect: PopupRect,
        value: f32,
    ) {
        if slider == SliderPopupType::None || self.active_slider() == slider {
            self.active_popup = ActiveCapturePopup::None;
        } else {
            self.active_popup = ActiveCapturePopup::SliderPopup(SliderPopupState {
                kind: slider,
                rect,
                value,
            });
        }
    }

    /// 互斥打开/切换下拉菜单。
    pub fn toggle_dropdown(&mut self, dropdown: DropdownType) {
        self.toggle_dropdown_with_rect(dropdown, PopupRect::default(), None);
    }

    pub fn toggle_dropdown_with_rect(
        &mut self,
        dropdown: DropdownType,
        rect: PopupRect,
        child_menu_rect: Option<PopupRect>,
    ) {
        if dropdown == DropdownType::None || self.active_dropdown() == dropdown {
            self.active_popup = ActiveCapturePopup::None;
        } else {
            self.active_popup = ActiveCapturePopup::DropdownMenu(DropdownMenuPopupState {
                kind: dropdown,
                rect,
                child_menu_rect,
            });
        }
    }

    pub fn toggle_customizer(&mut self, rect: PopupRect) {
        if self.is_customizer_open() {
            self.active_popup = ActiveCapturePopup::None;
        } else {
            self.active_popup = ActiveCapturePopup::ToolbarCustomizer(ToolbarCustomizerPopupState {
                rect,
                dragging_item_id: None,
                scale: 1.0,
            });
        }
    }

    pub fn open_submenu(&mut self, kind: SubmenuKind, rect: PopupRect) {
        if kind == SubmenuKind::None {
            self.active_popup = ActiveCapturePopup::None;
        } else {
            self.active_popup = ActiveCapturePopup::SubmenuPopup(SubmenuPopupState { kind, rect });
        }
    }

    pub fn open_size_menu(&mut self, rect: PopupRect, unit_dp: bool) {
        self.active_popup =
            ActiveCapturePopup::SizeMenuPopup(SizeMenuPopupState { rect, unit_dp });
    }

    pub fn open_aspect_ratio_popup(&mut self, rect: PopupRect, hovered_index: Option<usize>) {
        self.active_popup = ActiveCapturePopup::AspectRatioPopup(AspectRatioPopupState {
            rect,
            hovered_index,
        });
    }

    pub fn open_qr_result_popup(&mut self, rect: PopupRect, decoded_text: impl Into<String>) {
        self.active_popup = ActiveCapturePopup::QrResultPopup(QrResultPopupState {
            rect,
            decoded_text: decoded_text.into(),
            copied: false,
        });
    }

    /// 一键关闭全部二级弹层（用于 `Esc` 优先退出或开始画图）。
    pub fn dismiss_all_popups(&mut self) {
        self.active_popup = ActiveCapturePopup::None;
    }

    /// 是否存在任一打开中的样式弹层/下拉菜单。
    #[inline]
    pub const fn has_any_popup_open(&self) -> bool {
        self.active_popup.is_open()
    }

    /// 委托单一事实源遍历当前活跃弹层矩形。
    #[inline]
    pub fn for_each_active_popup_rect<F>(&self, emit: F)
    where
        F: FnMut(PopupRect),
    {
        self.active_popup.for_each_active_popup_rect(emit);
    }

    /// 委托单一事实源执行点击拦截判定。
    #[inline]
    pub fn is_point_blocked_by_popup(&self, x: f32, y: f32) -> bool {
        self.active_popup.is_point_blocked(x, y)
    }
}

/// 截图标注 `FeatureModule` 接入实现（开放封闭原则，无任何反向依赖）。
#[cfg(any(feature = "client", feature = "windows-pal"))]
pub struct CaptureMarkupModule {
    config: Arc<ConfigStore>,
    sidecar_store: Arc<MarkupSidecarStore>,
    toolbar_state: Arc<Mutex<CaptureToolbarState>>,
    watermark_policy_forced: bool,
}

#[cfg(any(feature = "client", feature = "windows-pal"))]
impl CaptureMarkupModule {
    pub fn new(config: Arc<ConfigStore>, sidecar_store: Arc<MarkupSidecarStore>) -> Self {
        let prefs = MarkupPreferences::load_from_config(&config);
        Self {
            config,
            sidecar_store,
            toolbar_state: Arc::new(Mutex::new(CaptureToolbarState::new(prefs))),
            watermark_policy_forced: false,
        }
    }

    pub fn with_watermark_policy_forced(mut self, forced: bool) -> Self {
        self.watermark_policy_forced = forced;
        self
    }

    pub fn sidecar_store(&self) -> &Arc<MarkupSidecarStore> {
        &self.sidecar_store
    }

    pub fn toolbar_state(&self) -> &Arc<Mutex<CaptureToolbarState>> {
        &self.toolbar_state
    }
}

#[cfg(any(feature = "client", feature = "windows-pal"))]
impl FeatureModule for CaptureMarkupModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: "capture_markup".to_string(),
            i18n_namespace: "capture".to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnHotkey,
            hotkeys: vec![HotkeySpec {
                action_id: "capture.region".to_string(),
                default_shortcut: "F1".to_string(),
                allow_in_fullscreen_default: true,
            }],
            config_sections: vec![
                ConfigSectionSpec {
                    section_pointer: CONFIG_MARKUP_ROOT.to_string(),
                    schema_version: 1,
                    defaults: json!({
                        "toolStyles": {
                            "rectangle": { "fillMode": false, "shapeBorderEnabled": true },
                            "ellipse": { "fillMode": false, "shapeBorderEnabled": true },
                            "number": { "fillMode": true }
                        }
                    }),
                },
                ConfigSectionSpec {
                    section_pointer: CONFIG_KEEP_EDITABLE_LAYERS.to_string(),
                    schema_version: 1,
                    defaults: Value::Bool(true),
                },
            ],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::GraphicsColorAndHdr,
                CompatDimension::I18n16LocalesAndRtl,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let mod_id = "capture_markup".to_string();

        // 1. capture.getEditableLayersStats
        {
            let store = Arc::clone(&self.sidecar_store);
            router.register_fn(mod_id.clone(), "capture.getEditableLayersStats", move |_req| {
                let stats = store.get_storage_stats();
                Ok(json!({
                    "enabled": store.is_enabled(),
                    "entryCount": stats.entry_count,
                    "totalBytes": stats.total_bytes,
                }))
            })?;
        }

        // 2. capture.clearEditableLayers
        {
            let store = Arc::clone(&self.sidecar_store);
            router.register_fn(mod_id.clone(), "capture.clearEditableLayers", move |_req| {
                let cleared = store.clear_all_sidecars();
                Ok(json!({
                    "success": true,
                    "clearedCount": cleared.entry_count,
                    "clearedEntries": cleared.entry_count,
                    "clearedBytes": cleared.total_bytes,
                }))
            })?;
        }

        // 3. capture.getMarkupPreferences
        {
            let config = Arc::clone(&self.config);
            router.register_fn(mod_id.clone(), "capture.getMarkupPreferences", move |_req| {
                let prefs = MarkupPreferences::load_from_config(&config);
                serde_json::to_value(&prefs).map_err(|e| {
                    RpcError::new("INTERNAL_ERROR", format!("serialize markup prefs failed: {e}"))
                })
            })?;
        }

        // 4. capture.updateMarkupPreferences
        {
            let config = Arc::clone(&self.config);
            let toolbar = Arc::clone(&self.toolbar_state);
            router.register_fn(mod_id.clone(), "capture.updateMarkupPreferences", move |req| {
                let patch_obj = if req.payload.get("capture").is_some() {
                    req.payload.clone()
                } else {
                    json!({ "capture": { "markup": req.payload } })
                };
                let changed = config
                    .merge_patch(&patch_obj, CONFIG_MARKUP_ROOT)
                    .map_err(|e| RpcError::new("INVALID_PARAMS", e))?;
                let reloaded = MarkupPreferences::load_from_config(&config);
                if let Ok(mut guard) = toolbar.lock() {
                    guard.preferences = reloaded.clone();
                }
                Ok(json!({
                    "changed": changed,
                    "toolStyles": {
                        "rectangle": reloaded.rectangle_fill_style,
                        "ellipse": reloaded.ellipse_fill_style,
                        "number": reloaded.number_fill_style,
                    }
                }))
            })?;
        }

        // 5. capture.getWatermarkConfig
        {
            let config = Arc::clone(&self.config);
            let forced = self.watermark_policy_forced;
            router.register_fn(mod_id.clone(), "capture.getWatermarkConfig", move |_req| {
                let enabled = is_global_watermark_enabled(&config, forced);
                Ok(json!({
                    "enabled": enabled,
                    "policyForced": forced,
                    "configKey": CONFIG_WATERMARK_ENABLED,
                }))
            })?;
        }

        // 6. capture.setWatermarkEnabled
        {
            let config = Arc::clone(&self.config);
            let forced = self.watermark_policy_forced;
            router.register_fn(mod_id, "capture.setWatermarkEnabled", move |req| {
                let desired = req
                    .payload
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| {
                        RpcError::new("INVALID_PARAMS", "missing boolean field 'enabled'")
                    })?;
                let ok = set_global_watermark_enabled(&config, desired, forced);
                Ok(json!({
                    "updated": ok,
                    "enabled": is_global_watermark_enabled(&config, forced),
                    "policyForced": forced,
                }))
            })?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_capture_popup_nine_variants_mutual_exclusion_and_ssot_rect_iteration() {
        let mut tb = CaptureToolbarState::new_core();
        assert!(!tb.has_any_popup_open());
        assert_eq!(tb.active_popup.kind_name(), "none");

        // 1. ToolbarCustomizer
        let customizer_rc = PopupRect::new(10.0, 20.0, 210.0, 120.0);
        tb.toggle_customizer(customizer_rc);
        assert!(tb.is_customizer_open());
        assert_eq!(tb.active_popup.kind_name(), "toolbar_customizer");
        assert!(tb.is_point_blocked_by_popup(50.0, 50.0));
        assert!(!tb.is_point_blocked_by_popup(300.0, 300.0));

        // 2. StylePopover 自动替换 ToolbarCustomizer
        let style_rc = PopupRect::new(100.0, 100.0, 260.0, 240.0);
        tb.toggle_style_popover_with_rect(StylePopoverType::ShapeFill, style_rc);
        assert!(!tb.is_customizer_open());
        assert_eq!(tb.active_popover(), StylePopoverType::ShapeFill);
        assert!(!tb.is_point_blocked_by_popup(50.0, 50.0));
        assert!(tb.is_point_blocked_by_popup(150.0, 150.0));

        // 3. DropdownMenu（主菜单 + 子菜单双矩形均由同一枚举分支驱动）
        let dd_main = PopupRect::new(200.0, 200.0, 320.0, 360.0);
        let dd_child = PopupRect::new(324.0, 220.0, 440.0, 320.0);
        tb.toggle_dropdown_with_rect(DropdownType::ArrowStyle, dd_main, Some(dd_child));
        assert_eq!(tb.active_popover(), StylePopoverType::None);
        assert_eq!(tb.active_dropdown(), DropdownType::ArrowStyle);
        let mut rects = Vec::new();
        tb.for_each_active_popup_rect(|r| rects.push(r));
        assert_eq!(rects, vec![dd_main, dd_child]);
        assert!(tb.is_point_blocked_by_popup(380.0, 260.0));

        // 4. SliderPopup
        tb.toggle_slider_popup_with_rect(
            SliderPopupType::StrokeWidth,
            PopupRect::new(50.0, 50.0, 220.0, 96.0),
            4.5,
        );
        assert_eq!(tb.active_dropdown(), DropdownType::None);
        assert_eq!(tb.active_slider(), SliderPopupType::StrokeWidth);

        // 5. SubmenuPopup
        tb.open_submenu(SubmenuKind::Shapes, PopupRect::new(20.0, 300.0, 160.0, 380.0));
        assert_eq!(tb.active_popup.kind_name(), "submenu_popup");

        // 6. SizeMenuPopup
        tb.open_size_menu(PopupRect::new(40.0, 40.0, 180.0, 140.0), true);
        assert_eq!(tb.active_popup.kind_name(), "size_menu_popup");

        // 7. AspectRatioPopup
        tb.open_aspect_ratio_popup(PopupRect::new(60.0, 60.0, 260.0, 200.0), Some(2));
        assert_eq!(tb.active_popup.kind_name(), "aspect_ratio_popup");

        // 8. QrResultPopup
        tb.open_qr_result_popup(PopupRect::new(80.0, 80.0, 340.0, 220.0), "https://tools3000.example");
        assert_eq!(tb.active_popup.kind_name(), "qr_result_popup");
        assert!(tb.is_point_blocked_by_popup(120.0, 120.0));

        // 9. None (dismiss)
        tb.dismiss_all_popups();
        assert!(!tb.has_any_popup_open());
        assert_eq!(tb.active_popup.kind_name(), "none");
        assert!(!tb.is_point_blocked_by_popup(120.0, 120.0));
    }
}
