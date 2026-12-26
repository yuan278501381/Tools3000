//! 截图标注工具栏/样式弹层互斥状态机与 `t3k-extension-sdk::FeatureModule` 注册中枢。
//!
//! 注册核心 RPC 路由：
//! - `capture.getEditableLayersStats`：查询 `#464` Sidecar 份数与磁盘总占用字节数；
//! - `capture.clearEditableLayers`：物理清空全部未打码 Sidecar；
//! - `capture.getMarkupPreferences`：读取完整标注偏好与 `#551` 独立填充槽快照；
//! - `capture.updateMarkupPreferences`：原子更新并持久化标注偏好；
//! - `capture.getWatermarkConfig` / `capture.setWatermarkEnabled`：单一水印开关控制。

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};

use crate::constants::{CONFIG_KEEP_EDITABLE_LAYERS, CONFIG_MARKUP_ROOT, CONFIG_WATERMARK_ENABLED};
use crate::preferences::MarkupPreferences;
use crate::sidecar::MarkupSidecarStore;
use crate::types::MarkupTool;
use crate::watermark::WatermarkRenderer;

/// 样式专属微面板类型（互斥打开，避免多个浮层重叠打架）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StylePopoverType {
    #[default]
    None,
    ShapeBorder,
    ShapeFill,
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

/// 下拉菜单类型。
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
    BeautyShellStyle,
    BeautyShellBg,
}

/// 工具栏与样式弹层互斥状态机。
#[derive(Debug, Clone)]
pub struct CaptureToolbarState {
    pub preferences: MarkupPreferences,
    pub active_popover: StylePopoverType,
    pub active_slider: SliderPopupType,
    pub active_dropdown: DropdownType,
    pub beauty_shell_enabled: bool,
    pub customizer_open: bool,
}

impl Default for CaptureToolbarState {
    fn default() -> Self {
        Self::new(MarkupPreferences::default())
    }
}

impl CaptureToolbarState {
    pub fn new(preferences: MarkupPreferences) -> Self {
        Self {
            preferences,
            active_popover: StylePopoverType::None,
            active_slider: SliderPopupType::None,
            active_dropdown: DropdownType::None,
            beauty_shell_enabled: false,
            customizer_open: false,
        }
    }

    /// 切换标注工具（同时关闭所有悬停/弹出微面板并严格保持 `#551` 独立填充槽不串台）。
    pub fn select_tool(&mut self, tool: MarkupTool) {
        self.dismiss_all_popups();
        self.preferences.select_tool(tool);
    }

    /// 互斥打开/切换样式微面板（自动收起滑块、下拉菜单与自定义器）。
    pub fn toggle_style_popover(&mut self, popover: StylePopoverType) {
        let next = if self.active_popover == popover {
            StylePopoverType::None
        } else {
            popover
        };
        self.dismiss_all_popups();
        self.active_popover = next;
    }

    /// 互斥打开/切换无级滑块面板。
    pub fn toggle_slider_popup(&mut self, slider: SliderPopupType) {
        let next = if self.active_slider == slider {
            SliderPopupType::None
        } else {
            slider
        };
        self.dismiss_all_popups();
        self.active_slider = next;
    }

    /// 互斥打开/切换下拉菜单。
    pub fn toggle_dropdown(&mut self, dropdown: DropdownType) {
        let next = if self.active_dropdown == dropdown {
            DropdownType::None
        } else {
            dropdown
        };
        self.dismiss_all_popups();
        self.active_dropdown = next;
    }

    /// 一键关闭全部二级弹层（用于 `Esc` 优先退出或开始画图）。
    pub fn dismiss_all_popups(&mut self) {
        self.active_popover = StylePopoverType::None;
        self.active_slider = SliderPopupType::None;
        self.active_dropdown = DropdownType::None;
        self.customizer_open = false;
    }

    /// 是否存在任一打开中的样式弹层/下拉菜单。
    #[inline]
    pub const fn has_any_popup_open(&self) -> bool {
        !matches!(self.active_popover, StylePopoverType::None)
            || !matches!(self.active_slider, SliderPopupType::None)
            || !matches!(self.active_dropdown, DropdownType::None)
            || self.customizer_open
    }
}

/// 截图标注 `FeatureModule` 接入实现（开放封闭原则，无任何反向依赖）。
pub struct CaptureMarkupModule {
    config: Arc<ConfigStore>,
    sidecar_store: Arc<MarkupSidecarStore>,
    toolbar_state: Arc<Mutex<CaptureToolbarState>>,
    watermark_policy_forced: bool,
}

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
                let enabled = WatermarkRenderer::is_global_enabled(&config, forced);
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
                let ok = WatermarkRenderer::set_global_enabled(&config, desired, forced);
                Ok(json!({
                    "updated": ok,
                    "enabled": WatermarkRenderer::is_global_enabled(&config, forced),
                    "policyForced": forced,
                }))
            })?;
        }

        Ok(())
    }
}
