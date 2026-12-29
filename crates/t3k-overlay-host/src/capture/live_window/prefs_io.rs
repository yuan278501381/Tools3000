//! 截图全量偏好配置读写、快捷键策略 SSOT 与 Tap-Only Shift 状态机 (`prefs_io.rs`)。
//!
//! 1:1 对齐 `main:CaptureMarkupPreferences.h`、`main:CaptureShortcutPolicy.h` 与 `main:CaptureOverlay.cpp`：
//! 1. 启动会话加载并实时落盘 `MarkupPreferences`、`BeautyShellOptions`、`showCrosshair`、
//!    `copyColorAutoExit`、SizeHUD 单位/选项、选区圆角、`afterSelectionAction`、`autoApplyLastRegion`、
//!    `autoBypassFullscreen`、首次引导完成标记与 `/capture/keys/*` 自定义动作快捷键；
//! 2. 落地 Tap-Only `Shift` 格式切换状态机（仅 `!ctrl && !alt && !is_auto_repeat` 按下置位，
//!    异键/鼠标/滚轮熔断，仅 `WM_KEYUP` 触发并弹 1200ms 格式 Toast）；
//! 3. 1:1 纠偏截图快捷键表（`Ctrl+S` -> 另存为 `35`、`Ctrl+Shift+S` -> 快速保存 `24`、
//!    数字键 `1..7` 切 7 色画笔、`Shift+1..5` 锁比例、`Shift+0` 切聚光灯、工具单键、
//!    无 Shift `/` 进历史活画布 & `,`/`.` 翻页、`Shift+/` (`?`) 展开快捷键表、方向键/WASD 分流）。

use std::path::PathBuf;

use serde_json::{Value, json};
use t3k_capture_grab::{AspectRatioPreset, HitArea, OverlayLifecycleState, OverlayModeKind};
use t3k_capture_markup::{
    BeautyBackgroundType, BeautyMacTheme, BeautyShellOptions, BeautyShellStyle, MarkupColor,
    MarkupPreferences, MarkupTool,
};
use t3k_config::ConfigStore;
use t3k_graphics::first_run_guide::CAPTURE_FIRST_RUN_GUIDE_TIP_ID;
use t3k_system::fs_atomic::atomic_write_bytes;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_ADD, VK_BACK, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F1, VK_F2, VK_F24, VK_LEFT, VK_LSHIFT,
    VK_NEXT, VK_OEM_2, VK_OEM_4, VK_OEM_6, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS,
    VK_PRIOR, VK_RETURN, VK_RIGHT, VK_RSHIFT, VK_SHIFT, VK_SUBTRACT, VK_TAB, VK_UP,
};

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::hud_transient::set_show_crosshair_override;
use crate::capture::live_window::toolbar_layout::{
    normalize_toolbar_hidden, normalize_toolbar_order,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::load_sandbox_config_from_dir;

/// 单条可自定义快捷键绑定（兼容 `"Ctrl+O"`、`"Shift+P"`、`"F3"`、`""` 解绑）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShortcutBindingSpec {
    pub canonical: String,
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
}

impl ShortcutBindingSpec {
    /// 解析诸如 `"Ctrl+Shift+O"` / `"P"` / `"F2"` / `""`（解绑）的快捷键表达式。
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("none")
            || trimmed.eq_ignore_ascii_case("off")
        {
            return Self::default();
        }
        let mut ctrl = false;
        let mut shift = false;
        let mut alt = false;
        let mut win = false;
        let mut vk: u16 = 0;

        for token in trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()) {
            let up = token.to_ascii_uppercase();
            match up.as_str() {
                "CTRL" | "CONTROL" => ctrl = true,
                "SHIFT" => shift = true,
                "ALT" | "MENU" => alt = true,
                "WIN" | "SUPER" | "META" => win = true,
                "TAB" => vk = VK_TAB.0,
                "ENTER" | "RETURN" => vk = VK_RETURN.0,
                "ESC" | "ESCAPE" => vk = VK_ESCAPE.0,
                "SPACE" => vk = 0x20,
                "DEL" | "DELETE" => vk = VK_DELETE.0,
                "BACKSPACE" | "BACK" => vk = VK_BACK.0,
                _ if up.len() == 1 => {
                    let b = up.as_bytes()[0];
                    if b.is_ascii_alphanumeric() {
                        vk = b as u16;
                    }
                }
                _ if up.starts_with('F') => {
                    if let Ok(n) = up[1..].parse::<u16>()
                        && (1..=24).contains(&n)
                    {
                        vk = VK_F1.0 + (n - 1);
                    }
                }
                _ => {}
            }
        }
        if vk == 0 {
            return Self::default();
        }
        Self {
            canonical: trimmed.to_string(),
            vk,
            ctrl,
            shift,
            alt,
            win,
        }
    }

    #[inline]
    pub fn matches(&self, vk: u16, ctrl: bool, shift: bool, alt: bool, win: bool) -> bool {
        self.vk != 0
            && self.vk == vk
            && self.ctrl == ctrl
            && self.shift == shift
            && self.alt == alt
            && self.win == win
    }
}

/// 截图选定态核心动作快捷键表（1:1 对齐 `main:CaptureShortcutPolicy.h::CaptureActionShortcuts`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureActionShortcuts {
    pub pin: ShortcutBindingSpec,
    pub ocr: ShortcutBindingSpec,
    pub translate: ShortcutBindingSpec,
    pub qr_code: ShortcutBindingSpec,
    pub scroll_capture: ShortcutBindingSpec,
}

impl Default for CaptureActionShortcuts {
    fn default() -> Self {
        Self {
            pin: ShortcutBindingSpec::parse("Ctrl+T"),
            ocr: ShortcutBindingSpec::parse("Ctrl+O"),
            translate: ShortcutBindingSpec::parse("Shift+T"),
            qr_code: ShortcutBindingSpec::parse("Ctrl+Q"),
            scroll_capture: ShortcutBindingSpec::parse("Shift+L"),
        }
    }
}

/// 截图运行期全量非标注偏好（1:1 对齐 `main` `/capture/*` 与 `/screenshot/*`）。
#[derive(Debug, Clone)]
pub struct CaptureRuntimePrefs {
    pub show_crosshair: bool,
    pub copy_color_auto_exit: bool,
    /// `"toolbar"` | `"copy"` | `"pin"` | `"ocr"` | `"translate"`
    pub after_selection_action: String,
    pub auto_apply_last_region: bool,
    pub auto_bypass_fullscreen: bool,
    pub keep_editable_layers: bool,
    /// `"append"` | `"replace_base"`
    pub reannotate_clipboard_policy: String,
    pub double_click_copy: bool,
    pub double_click_copy_while_marking: bool,
    /// `"standard"` | `"fine"`
    pub detect_granularity: String,
    pub first_run_guide_dismissed: bool,
    pub copy_to_clipboard: bool,
    pub save_to_file: bool,
    pub region_cycle_key: String,
    pub action_shortcuts: CaptureActionShortcuts,
}

impl Default for CaptureRuntimePrefs {
    fn default() -> Self {
        Self {
            show_crosshair: false,
            copy_color_auto_exit: true,
            after_selection_action: "toolbar".to_string(),
            auto_apply_last_region: false,
            auto_bypass_fullscreen: false,
            keep_editable_layers: true,
            reannotate_clipboard_policy: "replace_base".to_string(),
            double_click_copy: true,
            double_click_copy_while_marking: true,
            detect_granularity: "standard".to_string(),
            first_run_guide_dismissed: false,
            copy_to_clipboard: true,
            save_to_file: false,
            region_cycle_key: "R".to_string(),
            action_shortcuts: CaptureActionShortcuts::default(),
        }
    }
}

/// 解析当前运行时隔离目录中的 `config.json` 绝对路径（与 `native_win::load_sandbox_config` 同源）。
pub fn resolve_sandbox_config_path() -> PathBuf {
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    let nested = app_dir.join("config").join("config.json");
    if nested.is_file() || !app_dir.join("config.json").is_file() {
        nested
    } else {
        app_dir.join("config.json")
    }
}

/// 读取当前沙箱 JSON 配置根节点。
pub fn load_capture_config_root() -> Value {
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    load_sandbox_config_from_dir(&app_dir)
}

fn beauty_style_from_str(raw: &str) -> BeautyShellStyle {
    match raw.trim().to_ascii_lowercase().as_str() {
        "macos" | "macos_window" | "mac_window" | "1" => BeautyShellStyle::MacOsWindow,
        "minimal" | "minimal_frame" | "2" => BeautyShellStyle::MinimalFrame,
        "torn" | "torn_edge" | "3" => BeautyShellStyle::TornEdge,
        _ => BeautyShellStyle::Canvas,
    }
}

fn beauty_style_to_str(s: BeautyShellStyle) -> &'static str {
    match s {
        BeautyShellStyle::Canvas => "canvas",
        BeautyShellStyle::MacOsWindow => "macos_window",
        BeautyShellStyle::MinimalFrame => "minimal_frame",
        BeautyShellStyle::TornEdge => "torn_edge",
    }
}

fn beauty_mac_theme_from_str(raw: &str) -> BeautyMacTheme {
    match raw.trim().to_ascii_lowercase().as_str() {
        "light" | "1" => BeautyMacTheme::Light,
        "dark" | "2" => BeautyMacTheme::Dark,
        _ => BeautyMacTheme::Auto,
    }
}

fn beauty_mac_theme_to_str(t: BeautyMacTheme) -> &'static str {
    match t {
        BeautyMacTheme::Auto => "auto",
        BeautyMacTheme::Light => "light",
        BeautyMacTheme::Dark => "dark",
    }
}

fn beauty_bg_to_key(bg: BeautyBackgroundType) -> &'static str {
    match bg {
        BeautyBackgroundType::StudioSlate => "studio_slate",
        BeautyBackgroundType::PaperChalk => "paper_chalk",
        BeautyBackgroundType::SilkMist => "silk_mist",
        BeautyBackgroundType::MidnightGraphite => "midnight_graphite",
        BeautyBackgroundType::PureMinimal => "pure_minimal",
        BeautyBackgroundType::AiryGlacier => "airy_glacier",
        BeautyBackgroundType::DuskMountains => "dusk_mountains",
        BeautyBackgroundType::MistyLakeDawn => "misty_lake_dawn",
    }
}

/// 从 `ConfigStore` 读取美化外壳完整配置（兼容字符串键与历史数字枚举）。
pub fn load_beauty_shell_from_config(store: &ConfigStore, preserve_enabled: bool) -> BeautyShellOptions {
    let mut b = BeautyShellOptions::default();
    if preserve_enabled {
        b.enabled = store.get_or("/capture/beautyShell/enabled", false)
            || store.get_or("/capture/beautyShellEnabled", false);
    }
    if let Some(v) = store.get_value("/capture/beautyShell/style") {
        if let Some(s) = v.as_str() {
            b.style = beauty_style_from_str(s);
        } else if let Some(n) = v.as_i64() {
            b.style = beauty_style_from_str(&n.to_string());
        }
    }
    if let Some(v) = store.get_value("/capture/beautyShell/macTheme") {
        if let Some(s) = v.as_str() {
            b.mac_theme = beauty_mac_theme_from_str(s);
        } else if let Some(n) = v.as_i64() {
            b.mac_theme = beauty_mac_theme_from_str(&n.to_string());
        }
    }
    if let Some(v) = store.get_value("/capture/beautyShell/bgType") {
        if let Some(s) = v.as_str() {
            b.bg_type = BeautyBackgroundType::from_key(s);
        } else if let Some(n) = v.as_u64() {
            b.bg_type = match n {
                0 => BeautyBackgroundType::StudioSlate,
                1 => BeautyBackgroundType::PaperChalk,
                2 => BeautyBackgroundType::SilkMist,
                3 => BeautyBackgroundType::MidnightGraphite,
                4 => BeautyBackgroundType::PureMinimal,
                5 => BeautyBackgroundType::AiryGlacier,
                6 => BeautyBackgroundType::DuskMountains,
                7 => BeautyBackgroundType::MistyLakeDawn,
                _ => BeautyBackgroundType::PaperChalk,
            };
        }
    }
    b.padding = store.get_or("/capture/beautyShell/padding", b.padding).clamp(0, 128);
    b.corner_radius = store
        .get_or("/capture/beautyShell/cornerRadius", b.corner_radius as f64)
        .clamp(0.0, 48.0) as f32;
    b.torn_edges_mask = store
        .get_or("/capture/beautyShell/tornEdgesMask", b.torn_edges_mask as u64)
        .min(0x0F) as u8;
    b.minimal_frame_show_shadow = store.get_or(
        "/capture/beautyShell/minimalFrameShowShadow",
        b.minimal_frame_show_shadow,
    );
    b.minimal_frame_border = store.get_or(
        "/capture/beautyShell/minimalFrameBorder",
        b.minimal_frame_border,
    );
    b
}

/// 将 `BeautyShellOptions` 写回 `ConfigStore`。
pub fn save_beauty_shell_to_config(b: &BeautyShellOptions, store: &ConfigStore) {
    let _ = store.set_value("/capture/beautyShell/enabled", json!(b.enabled));
    let _ = store.set_value("/capture/beautyShell/style", json!(beauty_style_to_str(b.style)));
    let _ = store.set_value(
        "/capture/beautyShell/macTheme",
        json!(beauty_mac_theme_to_str(b.mac_theme)),
    );
    let _ = store.set_value("/capture/beautyShell/bgType", json!(beauty_bg_to_key(b.bg_type)));
    let _ = store.set_value("/capture/beautyShell/padding", json!(b.padding));
    let _ = store.set_value("/capture/beautyShell/cornerRadius", json!(b.corner_radius));
    let _ = store.set_value("/capture/beautyShell/tornEdgesMask", json!(b.torn_edges_mask));
    let _ = store.set_value(
        "/capture/beautyShell/minimalFrameShowShadow",
        json!(b.minimal_frame_show_shadow),
    );
    let _ = store.set_value(
        "/capture/beautyShell/minimalFrameBorder",
        json!(b.minimal_frame_border),
    );
}

/// 从 `ConfigStore` 读取 `CaptureRuntimePrefs`（含自定义动作快捷键、首次引导标记、十字线、自动退出等）。
pub fn load_runtime_prefs_from_config(store: &ConfigStore) -> CaptureRuntimePrefs {
    let tip_ptr = format!("/ui/dismissedTips/{CAPTURE_FIRST_RUN_GUIDE_TIP_ID}");
    let first_run_guide_dismissed = store.get_or(&tip_ptr, false)
        || store.get_or("/capture/firstRunGuideDismissed", false);

    // 1:1 加载自定义动作快捷键（优先 /capture/keys/*，兼容 /capture/actionShortcuts/*）
    let load_key = |primary: &str, alt: &str, def: &ShortcutBindingSpec| -> ShortcutBindingSpec {
        if let Some(v) = store.get_value(primary).or_else(|| store.get_value(alt))
            && let Some(s) = v.as_str()
        {
            return ShortcutBindingSpec::parse(s);
        }
        def.clone()
    };
    let defs = CaptureActionShortcuts::default();
    let action_shortcuts = CaptureActionShortcuts {
        pin: load_key("/capture/keys/pin", "/capture/actionShortcuts/pin", &defs.pin),
        ocr: load_key("/capture/keys/ocr", "/capture/actionShortcuts/ocr", &defs.ocr),
        translate: load_key(
            "/capture/keys/translate",
            "/capture/actionShortcuts/translate",
            &defs.translate,
        ),
        qr_code: load_key(
            "/capture/keys/qrCode",
            "/capture/actionShortcuts/qrCode",
            &defs.qr_code,
        ),
        scroll_capture: load_key(
            "/capture/keys/scrollCapture",
            "/capture/actionShortcuts/scrollCapture",
            &defs.scroll_capture,
        ),
    };

    CaptureRuntimePrefs {
        show_crosshair: store.get_or("/capture/showCrosshair", false),
        copy_color_auto_exit: store.get_or("/capture/copyColorAutoExit", true),
        after_selection_action: store
            .get_or("/capture/afterSelectionAction", "toolbar".to_string())
            .trim()
            .to_ascii_lowercase(),
        auto_apply_last_region: store.get_or("/capture/autoApplyLastRegion", false),
        auto_bypass_fullscreen: store.get_or("/capture/autoBypassFullscreen", false),
        keep_editable_layers: store.get_or("/capture/keepEditableLayers", true),
        reannotate_clipboard_policy: store
            .get_or(
                "/capture/reannotateClipboardPolicy",
                "replace_base".to_string(),
            )
            .trim()
            .to_ascii_lowercase(),
        double_click_copy: store.get_or("/capture/doubleClickCopy", true),
        double_click_copy_while_marking: store
            .get_or("/capture/doubleClickCopyWhileMarking", true),
        detect_granularity: store
            .get_or("/capture/detectGranularity", "standard".to_string())
            .trim()
            .to_ascii_lowercase(),
        copy_to_clipboard: store.get_or("/capture/copyToClipboard", true),
        save_to_file: store.get_or("/capture/saveToFile", false),
        region_cycle_key: store.get_or("/capture/regionHistoryCycleKey", "R".to_string()),
        first_run_guide_dismissed,
        action_shortcuts,
    }
}

/// 启动截图/标注会话前全量加载偏好到 `CaptureOverlayMultiMonitor`（[3.3] 根治全链路 0 加载）。
pub fn load_all_capture_prefs_into_overlay(
    ov: &mut CaptureOverlayMultiMonitor,
    preserve_saved_output_frame: bool,
) {
    let root = load_capture_config_root();
    let store = ConfigStore::from_value(root);

    let markup_prefs = MarkupPreferences::load_from_config(&store);
    ov.preferences = markup_prefs.clone();
    ov.toolbar.preferences = markup_prefs;

    ov.beauty_shell = load_beauty_shell_from_config(&store, preserve_saved_output_frame);
    if preserve_saved_output_frame {
        ov.scene.corner_radius = store
            .get_or("/screenshot/cornerRadius", 0.0f64)
            .clamp(0.0, 48.0) as f32;
    } else {
        ov.scene.corner_radius = 0.0;
    }

    let size_unit = store.get_or("/capture/sizeUnit", "px".to_string());
    ov.size_unit_dp = size_unit.eq_ignore_ascii_case("dp");
    ov.show_pos_in_hud = store.get_or("/capture/showSizePosition", true);
    ov.show_unit_in_hud = store.get_or("/capture/showSizeUnit", true);

    ov.runtime_prefs = load_runtime_prefs_from_config(&store);
    set_show_crosshair_override(Some(ov.runtime_prefs.show_crosshair));
    crate::capture::live_window::shortcut_hint::set_shortcut_hints_enabled_cache(
        store.get_or("/capture/showShortcutHints", true),
    );

    // 水印开关与文本/图片路径加载
    ov.watermark_enabled = store.get_or("/capture/watermark/enabled", false);
    ov.watermark_config.enabled = ov.watermark_enabled;
    ov.watermark_config.image_path = store.get_or("/capture/watermark/imagePath", String::new());
    let wm_text: String = store.get_or("/capture/watermark/textTemplate", String::new());
    if !wm_text.trim().is_empty() {
        ov.watermark_config.text_template = wm_text;
    }
    ov.watermark_config.opacity = store
        .get_or("/capture/watermark/opacity", ov.watermark_config.opacity as f64)
        .clamp(0.03, 1.0) as f32;
    ov.watermark_config.scale = store
        .get_or("/capture/watermark/scale", ov.watermark_config.scale as f64)
        .clamp(0.4, 3.0) as f32;
}

/// 异步防抖落盘快照载体（在 UI 线程无锁拷贝后由后台线程原子写盘，绝不阻塞 144Hz 渲染主循环，D-08）。
#[derive(Clone)]
pub struct CapturePrefsFlushSnapshot {
    pub preferences: MarkupPreferences,
    pub beauty_shell: BeautyShellOptions,
    pub corner_radius: f32,
    pub size_unit_dp: bool,
    pub show_pos_in_hud: bool,
    pub show_unit_in_hud: bool,
    pub runtime_prefs: CaptureRuntimePrefs,
}

impl CapturePrefsFlushSnapshot {
    pub fn capture_from(ov: &CaptureOverlayMultiMonitor) -> Self {
        Self {
            preferences: ov.preferences.clone(),
            beauty_shell: ov.beauty_shell.clone(),
            corner_radius: ov.scene.corner_radius,
            size_unit_dp: ov.size_unit_dp,
            show_pos_in_hud: ov.show_pos_in_hud,
            show_unit_in_hud: ov.show_unit_in_hud,
            runtime_prefs: ov.runtime_prefs.clone(),
        }
    }

    pub fn write_atomic(&self) -> Result<(), String> {
        let cfg_path = resolve_sandbox_config_path();
        let existing = std::fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let store = ConfigStore::from_value(existing);

        let _ = self.preferences.save_to_config(&store);
        save_beauty_shell_to_config(&self.beauty_shell, &store);
        let _ = store.set_value(
            "/screenshot/cornerRadius",
            json!(self.corner_radius.clamp(0.0, 48.0)),
        );
        let _ = store.set_value(
            "/capture/sizeUnit",
            json!(if self.size_unit_dp { "dp" } else { "px" }),
        );
        let _ = store.set_value("/capture/showSizePosition", json!(self.show_pos_in_hud));
        let _ = store.set_value("/capture/showSizeUnit", json!(self.show_unit_in_hud));
        let _ = store.set_value(
            "/capture/showCrosshair",
            json!(self.runtime_prefs.show_crosshair),
        );
        let _ = store.set_value(
            "/capture/copyColorAutoExit",
            json!(self.runtime_prefs.copy_color_auto_exit),
        );
        let _ = store.set_value(
            "/capture/afterSelectionAction",
            json!(self.runtime_prefs.after_selection_action),
        );
        let _ = store.set_value(
            "/capture/detectGranularity",
            json!(self.runtime_prefs.detect_granularity),
        );
        if self.runtime_prefs.first_run_guide_dismissed {
            let tip_ptr = format!("/ui/dismissedTips/{CAPTURE_FIRST_RUN_GUIDE_TIP_ID}");
            let _ = store.set_value(&tip_ptr, json!(true));
            let _ = store.set_value("/capture/firstRunGuideDismissed", json!(true));
        }

        let snap = store.snapshot();
        if let Some(parent) = cfg_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let bytes = serde_json::to_vec_pretty(&snap).map_err(|e| e.to_string())?;
        atomic_write_bytes(&cfg_path, &bytes, false).map_err(|e| e.to_string())?;

        if OverlayIpcClient::global().has_pipe_session() {
            let _ = OverlayIpcClient::global().notify_host(
                "capture.prefsChanged",
                json!({
                    "sizeUnit": if self.size_unit_dp { "dp" } else { "px" },
                    "showSizePosition": self.show_pos_in_hud,
                    "showSizeUnit": self.show_unit_in_hud,
                    "showCrosshair": self.runtime_prefs.show_crosshair,
                    "copyColorAutoExit": self.runtime_prefs.copy_color_auto_exit,
                    "afterSelectionAction": self.runtime_prefs.after_selection_action,
                    "detectGranularity": self.runtime_prefs.detect_granularity,
                    "cornerRadius": self.corner_radius,
                }),
            );
        }
        Ok(())
    }
}

/// 在后台独立线程中执行一次防抖异步原子落盘（D-08，不阻塞主线程渲染与输入）。
pub fn flush_capture_prefs_snapshot_async(snap: CapturePrefsFlushSnapshot) {
    let _ = std::thread::Builder::new()
        .name("t3k-capture-prefs-flush".to_string())
        .spawn(move || {
            let _ = snap.write_atomic();
        });
}

/// 将当前 `CaptureOverlayMultiMonitor` 的标注/美壳/SizeHUD/圆角/引导状态原子落盘到 `config.json`。
pub fn save_all_capture_prefs_from_overlay(ov: &CaptureOverlayMultiMonitor) -> Result<(), String> {
    CapturePrefsFlushSnapshot::capture_from(ov).write_atomic()
}

/// 响应来自 P1 的 `capture.toolbarConfigChanged` 跨进程实时热刷广播（[3.14]）。
pub fn apply_toolbar_config_changed_payload(
    ov: &mut CaptureOverlayMultiMonitor,
    payload: &Value,
) {
    if let Some(order_arr) = payload
        .get("toolbarOrder")
        .or_else(|| payload.get("order"))
        .and_then(Value::as_array)
    {
        let raw: Vec<String> = order_arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        ov.toolbar_order = normalize_toolbar_order(&raw);
        ov.locked_toolbar_anchor = None;
    }
    if let Some(hidden_arr) = payload
        .get("toolbarHidden")
        .or_else(|| payload.get("hidden"))
        .and_then(Value::as_array)
    {
        let raw: Vec<String> = hidden_arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        ov.toolbar_hidden = normalize_toolbar_hidden(&raw);
        ov.locked_toolbar_anchor = None;
    }
    if let Some(v) = payload.get("showCrosshair").and_then(Value::as_bool) {
        ov.runtime_prefs.show_crosshair = v;
        set_show_crosshair_override(Some(v));
    }
    if let Some(v) = payload.get("copyColorAutoExit").and_then(Value::as_bool) {
        ov.runtime_prefs.copy_color_auto_exit = v;
    }
    if let Some(v) = payload.get("afterSelectionAction").and_then(Value::as_str) {
        ov.runtime_prefs.after_selection_action = v.trim().to_ascii_lowercase();
    }
    if let Some(v) = payload.get("detectGranularity").and_then(Value::as_str) {
        ov.runtime_prefs.detect_granularity = v.trim().to_ascii_lowercase();
    }
    if let Some(v) = payload.get("sizeUnit").and_then(Value::as_str) {
        ov.size_unit_dp = v.eq_ignore_ascii_case("dp");
    }
    if let Some(keys) = payload
        .get("keys")
        .or_else(|| payload.get("actionShortcuts"))
        .and_then(Value::as_object)
    {
        if let Some(s) = keys.get("pin").and_then(Value::as_str) {
            ov.runtime_prefs.action_shortcuts.pin = ShortcutBindingSpec::parse(s);
        }
        if let Some(s) = keys.get("ocr").and_then(Value::as_str) {
            ov.runtime_prefs.action_shortcuts.ocr = ShortcutBindingSpec::parse(s);
        }
        if let Some(s) = keys.get("translate").and_then(Value::as_str) {
            ov.runtime_prefs.action_shortcuts.translate = ShortcutBindingSpec::parse(s);
        }
        if let Some(s) = keys.get("qrCode").and_then(Value::as_str) {
            ov.runtime_prefs.action_shortcuts.qr_code = ShortcutBindingSpec::parse(s);
        }
        if let Some(s) = keys.get("scrollCapture").and_then(Value::as_str) {
            ov.runtime_prefs.action_shortcuts.scroll_capture = ShortcutBindingSpec::parse(s);
        }
    }
    if let Some(v) = payload.get("showShortcutHints").and_then(Value::as_bool) {
        crate::capture::live_window::shortcut_hint::set_shortcut_hints_enabled_cache(v);
    }
    // 若载荷指示全量刷新（例如设置页修改了标注默认样式/美壳），同步重读磁盘配置
    if payload.get("reloadAll").and_then(Value::as_bool).unwrap_or(false)
        || payload.get("markup").is_some()
        || payload.get("beautyShell").is_some()
    {
        load_all_capture_prefs_into_overlay(ov, false);
    } else if payload.get("showShortcutHints").is_none() {
        let _ = crate::capture::live_window::shortcut_hint::refresh_shortcut_hints_enabled_cache();
    }
    crate::capture::live_window::toolbar_layout::reset_toolbar_anchor_cache();
    crate::capture::live_window::scene_render::clear_toolbar_layout_cache();
}

// ── Tap-Only Shift 格式切换状态机（1:1 复刻 main:CaptureShortcutPolicy.h:549-586）────

#[inline]
pub const fn is_shift_vk(vk: u16) -> bool {
    vk == VK_SHIFT.0 || vk == VK_LSHIFT.0 || vk == VK_RSHIFT.0
}

#[inline]
pub const fn is_arrow_vk(vk: u16) -> bool {
    vk == VK_UP.0 || vk == VK_DOWN.0 || vk == VK_LEFT.0 || vk == VK_RIGHT.0
}

#[inline]
pub const fn is_wasd_vk(vk: u16) -> bool {
    vk == b'W' as u16 || vk == b'A' as u16 || vk == b'S' as u16 || vk == b'D' as u16
}

/// 1:1 复刻 `main` Tap-Only `Shift` 颜色格式切换状态机。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShiftTapState {
    pub candidate: bool,
}

impl ShiftTapState {
    /// `WM_KEYDOWN` / `WM_SYSKEYDOWN` 时更新候选态：
    /// 仅首次纯按下 Shift（`!ctrl && !alt && !is_auto_repeat`）置 `true`，任何异键或硬件连发立刻熔断。
    #[inline]
    pub fn on_key_down(&mut self, vk: u16, is_auto_repeat: bool, ctrl: bool, alt: bool) {
        if is_shift_vk(vk) {
            self.candidate = !(ctrl || alt || is_auto_repeat);
        } else {
            self.candidate = false;
        }
    }

    /// 鼠标点击、拖拽或滚轮活动时立刻熔断（杜绝 `Shift+拖拽` 松开 Shift 误切颜色格式）。
    #[inline]
    pub fn cancel(&mut self) {
        self.candidate = false;
    }

    /// `WM_KEYUP` / `WM_SYSKEYUP` 时解析：仅候选仍有效且非历史/文本/标绘/操纵态才返回 `true` 切换格式。
    #[inline]
    pub fn on_key_up(
        &mut self,
        vk: u16,
        ctrl: bool,
        alt: bool,
        allow_cycle: bool,
    ) -> bool {
        if !is_shift_vk(vk) {
            return false;
        }
        let was = std::mem::replace(&mut self.candidate, false);
        was && !ctrl && !alt && allow_cycle
    }
}

/// `Shift+C / Shift+K / Shift+I` 互补颜色格式索引：当前为 HEX(0) 则取 RGB(1)，其余取 HEX(0)。
#[inline]
pub const fn alternate_loupe_color_format(current_fmt: usize) -> usize {
    if current_fmt == 0 { 1 } else { 0 }
}

/// 8 种颜色格式短名称（供 1200ms 格式切换 Toast 展示）。
pub const fn loupe_color_format_short_name(fmt: usize) -> &'static str {
    match fmt % 8 {
        0 => "HEX",
        1 => "RGB",
        2 => "RGBA",
        3 => "0xHEX",
        4 => "HSL",
        5 => "HSV",
        6 => "CMYK",
        _ => "DEC",
    }
}

/// `main` 二级属性栏 1..7 预设画笔色（统一引用 `t3k_capture_markup::QUICK_PALETTE_COLORS` 单一事实源，D-21）。
pub const fn preset_color_from_digit_vk(vk: u16) -> Option<MarkupColor> {
    if vk >= 0x31 && vk <= 0x37 {
        Some(t3k_capture_markup::QUICK_PALETTE_COLORS[(vk - 0x31) as usize])
    } else {
        None
    }
}

/// `Shift + 1..5` 预设宽高比（1:1 对齐 `aspectPresetFromDigit`）。
pub const fn aspect_preset_from_digit_vk(vk: u16) -> Option<AspectRatioPreset> {
    match vk {
        0x31 => Some(AspectRatioPreset::Free),
        0x32 => Some(AspectRatioPreset::Ratio1x1),
        0x33 => Some(AspectRatioPreset::Ratio4x3),
        0x34 => Some(AspectRatioPreset::Ratio16x9),
        0x35 => Some(AspectRatioPreset::Ratio9x16),
        _ => None,
    }
}

// ── 1:1 快捷键决策路由（对齐 main:CaptureShortcutPolicy.h:616-985）────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureKeyAction {
    None,
    HierarchicalEscape,
    ToggleHintExpand,
    ToggleHistoryMode,
    StepHistoryPrev,
    StepHistoryNext,
    CycleRegionHistory { newer: bool },
    PinSelection,
    ExtractTextFromSelection,
    TranslateSelection,
    ScanQrCodeSelection,
    StartScrollCapture,
    SelectFullScreen,
    CopySelectionAndFinish,
    SaveSelectionAs,
    QuickSaveSelection,
    UndoMarkup,
    RedoMarkup,
    ClearAllMarkup,
    DeleteSelectedElement,
    MoveCursorPixels { dx: i32, dy: i32 },
    NudgeSelectionOrElement { dx: i32, dy: i32 },
    ResizeSelectionByKey { handle: HitArea, dx: i32, dy: i32 },
    StepWindowHierarchy { delta: i32 },
    CopyPixelColor { alternate: bool },
    LockAspectRatio(AspectRatioPreset),
    ConfirmOrCommitUi,
    ReEditSelectedText { select_all: bool },
    ToggleBeautyShell,
    CycleBeautyShellTheme,
    CycleBeautyShellPadding,
    AdjustNumberCounter { delta: i32 },
    AdjustCornerRadius { delta: i32 },
    AdjustStrokeWidth { delta: i32 },
    SelectPresetColor(MarkupColor),
    ToggleMarkupTool(MarkupTool),
}

#[derive(Debug, Clone, Copy)]
pub struct CaptureKeyEvalContext {
    pub mode: OverlayModeKind,
    pub lifecycle: OverlayLifecycleState,
    pub has_selection: bool,
    pub dragging: bool,
    pub is_marking: bool,
    pub is_manipulating: bool,
    pub is_long_image: bool,
    pub has_detected_hierarchy: bool,
    pub is_markup_tool_active: bool,
    pub current_tool: Option<MarkupTool>,
    pub active_element_tool: Option<MarkupTool>,
    pub region_cycle_vk: u16,
}

fn direction_delta(vk: u16, step: i32) -> (i32, i32) {
    match vk {
        x if x == VK_LEFT.0 || x == b'A' as u16 => (-step, 0),
        x if x == VK_RIGHT.0 || x == b'D' as u16 => (step, 0),
        x if x == VK_UP.0 || x == b'W' as u16 => (0, -step),
        x if x == VK_DOWN.0 || x == b'S' as u16 => (0, step),
        _ => (0, 0),
    }
}

/// 纯函数：1:1 复刻 `main:CaptureShortcutPolicy::resolveKeyDown`（严格消灭 `Ctrl+S` 错切荧光笔、数字键错位与 `/` 冲突）。
#[allow(clippy::too_many_arguments)]
pub fn resolve_capture_key_down(
    ctx: &CaptureKeyEvalContext,
    vk: u16,
    ctrl: bool,
    shift: bool,
    alt: bool,
    win: bool,
    shortcuts: &CaptureActionShortcuts,
) -> CaptureKeyAction {
    const STEP_FINE: i32 = 1;
    const STEP_FAST: i32 = 10;

    let is_screenshot = ctx.mode == OverlayModeKind::Screenshot;
    let has_sel = ctx.has_selection;
    let has_elem = ctx.active_element_tool.is_some();

    // 1. Shift+/ 即 `?` 展开/收起快捷键矩阵；无 Shift 的 `/` 专司历史活画布！
    if !ctrl && !alt && !win && vk == VK_OEM_2.0 {
        if shift {
            return CaptureKeyAction::ToggleHintExpand;
        }
        if is_screenshot && !ctx.is_long_image && !ctx.is_marking && !ctx.is_manipulating {
            return CaptureKeyAction::ToggleHistoryMode;
        }
    }

    // 2. 历史截图活画布翻页 (`,` / `.`)
    if is_screenshot
        && !ctx.is_long_image
        && !ctx.is_marking
        && !ctx.is_manipulating
        && !ctrl
        && !alt
        && !win
        && !shift
    {
        if vk == VK_OEM_COMMA.0 {
            return CaptureKeyAction::StepHistoryPrev;
        }
        if vk == VK_OEM_PERIOD.0 {
            return CaptureKeyAction::StepHistoryNext;
        }
    }

    // 3. Esc 分级退出
    if vk == VK_ESCAPE.0 {
        return CaptureKeyAction::HierarchicalEscape;
    }

    // 4. 选定态自定义动作快捷键优先（Pin / OCR / Translate / QR / Scroll）
    if has_sel && is_screenshot {
        if shortcuts.pin.matches(vk, ctrl, shift, alt, win) {
            return CaptureKeyAction::PinSelection;
        }
        if shortcuts.ocr.matches(vk, ctrl, shift, alt, win) {
            return CaptureKeyAction::ExtractTextFromSelection;
        }
        if shortcuts.translate.matches(vk, ctrl, shift, alt, win) {
            return CaptureKeyAction::TranslateSelection;
        }
        if shortcuts.qr_code.matches(vk, ctrl, shift, alt, win) {
            return CaptureKeyAction::ScanQrCodeSelection;
        }
        if !ctx.is_long_image && shortcuts.scroll_capture.matches(vk, ctrl, shift, alt, win) {
            return CaptureKeyAction::StartScrollCapture;
        }
        if ctrl
            && shift
            && !alt
            && !win
            && vk == b'O' as u16
            && shortcuts.ocr.canonical.eq_ignore_ascii_case("Ctrl+O")
        {
            return CaptureKeyAction::ExtractTextFromSelection;
        }
    }

    // 4b. Selecting 预选态带修饰/功能键 QR 快捷键自动锁选并解码
    if !has_sel && is_screenshot && !ctx.dragging {
        let is_mod_or_fn = ctrl || alt || win || (VK_F1.0..=VK_F24.0).contains(&vk);
        if is_mod_or_fn && shortcuts.qr_code.matches(vk, ctrl, shift, alt, win) {
            return CaptureKeyAction::ScanQrCodeSelection;
        }
    }

    // 5. Alt 组合键专属路由（Alt+方向键微调左/上边；Alt+B 切美壳边距；Alt+A 切箭头）
    if alt {
        if !ctrl && !win && has_sel {
            if !has_elem && is_arrow_vk(vk) {
                let step = if shift { STEP_FAST } else { STEP_FINE };
                let (dx, dy) = direction_delta(vk, step);
                let handle = if vk == VK_LEFT.0 || vk == VK_RIGHT.0 {
                    HitArea::L
                } else {
                    HitArea::T
                };
                return CaptureKeyAction::ResizeSelectionByKey { handle, dx, dy };
            }
            if is_screenshot && !shift {
                if vk == b'B' as u16 {
                    return CaptureKeyAction::CycleBeautyShellPadding;
                }
                if vk == b'A' as u16 {
                    return CaptureKeyAction::ToggleMarkupTool(MarkupTool::Arrow);
                }
            }
        }
        return CaptureKeyAction::None;
    }

    // 6. Ctrl 组合快捷键（彻底根治 Ctrl+S 错切荧光笔！）
    if ctrl && !win {
        if vk == b'A' as u16 && !shift {
            return CaptureKeyAction::SelectFullScreen;
        }
        if vk == b'C' as u16 && !shift {
            return CaptureKeyAction::CopySelectionAndFinish;
        }
        if has_sel && is_screenshot {
            if vk == b'S' as u16 {
                return if shift {
                    CaptureKeyAction::QuickSaveSelection
                } else {
                    CaptureKeyAction::SaveSelectionAs
                };
            }
            if vk == b'Z' as u16 {
                return if shift {
                    CaptureKeyAction::RedoMarkup
                } else {
                    CaptureKeyAction::UndoMarkup
                };
            }
            if vk == b'Y' as u16 && !shift {
                return CaptureKeyAction::RedoMarkup;
            }
            if shift && (vk == VK_DELETE.0 || vk == VK_BACK.0) {
                return CaptureKeyAction::ClearAllMarkup;
            }
        }
        if has_sel && is_arrow_vk(vk) {
            let (dx, dy) = direction_delta(vk, STEP_FAST);
            if shift && !has_elem {
                let handle = if vk == VK_LEFT.0 || vk == VK_RIGHT.0 {
                    HitArea::R
                } else {
                    HitArea::B
                };
                return CaptureKeyAction::ResizeSelectionByKey { handle, dx, dy };
            }
            return CaptureKeyAction::NudgeSelectionOrElement { dx, dy };
        }
        if !has_sel && (is_arrow_vk(vk) || vk == b'W' as u16 || vk == b'S' as u16 || vk == b'D' as u16) {
            let (dx, dy) = direction_delta(vk, STEP_FAST);
            return CaptureKeyAction::MoveCursorPixels { dx, dy };
        }
        return CaptureKeyAction::None;
    }

    if win {
        return CaptureKeyAction::None;
    }

    // 7. 无选区态（Selecting）
    if !has_sel {
        // 历史选区快速复用 R / Shift+R
        if ctx.region_cycle_vk != 0 && vk == ctx.region_cycle_vk && !ctx.dragging {
            return CaptureKeyAction::CycleRegionHistory { newer: shift };
        }
        if is_wasd_vk(vk) || is_arrow_vk(vk) {
            let step = if shift { STEP_FAST } else { STEP_FINE };
            let (dx, dy) = direction_delta(vk, step);
            return CaptureKeyAction::MoveCursorPixels { dx, dy };
        }
        if !ctx.dragging && ctx.has_detected_hierarchy {
            if vk == VK_TAB.0 {
                return CaptureKeyAction::StepWindowHierarchy {
                    delta: if shift { -1 } else { 1 },
                };
            }
            if !shift && (vk == VK_OEM_6.0 || vk == VK_PRIOR.0) {
                return CaptureKeyAction::StepWindowHierarchy { delta: 1 };
            }
            if !shift && (vk == VK_OEM_4.0 || vk == VK_NEXT.0) {
                return CaptureKeyAction::StepWindowHierarchy { delta: -1 };
            }
        }
        if vk == b'C' as u16 || vk == b'K' as u16 || vk == b'I' as u16 {
            return CaptureKeyAction::CopyPixelColor { alternate: shift };
        }
        if shift && (0x31..=0x35).contains(&vk)
            && let Some(preset) = aspect_preset_from_digit_vk(vk)
        {
            return CaptureKeyAction::LockAspectRatio(preset);
        }
        if !shift && vk == VK_RETURN.0 {
            return CaptureKeyAction::ConfirmOrCommitUi;
        }
        if is_screenshot && !ctx.dragging && shortcuts.qr_code.matches(vk, false, shift, false, false) {
            return CaptureKeyAction::ScanQrCodeSelection;
        }
        return CaptureKeyAction::None;
    }

    // 8. 已锁定选区态 (has_sel == true, !ctrl, !alt, !win)
    if is_wasd_vk(vk) || is_arrow_vk(vk) {
        if has_elem {
            let step = if shift { STEP_FAST } else { STEP_FINE };
            let (dx, dy) = direction_delta(vk, step);
            return CaptureKeyAction::NudgeSelectionOrElement { dx, dy };
        }
        if shift {
            let (dx, dy) = direction_delta(vk, STEP_FINE);
            let handle = if vk == VK_LEFT.0 || vk == VK_RIGHT.0 || vk == b'A' as u16 || vk == b'D' as u16 {
                HitArea::R
            } else {
                HitArea::B
            };
            return CaptureKeyAction::ResizeSelectionByKey { handle, dx, dy };
        }
        let (dx, dy) = direction_delta(vk, STEP_FINE);
        return CaptureKeyAction::NudgeSelectionOrElement { dx, dy };
    }

    if shift && is_screenshot && !ctx.is_marking {
        if vk == 0x30 {
            return CaptureKeyAction::ToggleMarkupTool(MarkupTool::Spotlight);
        }
        if vk == 0x31 && ctx.is_markup_tool_active && ctx.current_tool == Some(MarkupTool::Spotlight) {
            return CaptureKeyAction::ToggleMarkupTool(MarkupTool::Rectangle);
        }
        if (0x31..=0x35).contains(&vk)
            && let Some(preset) = aspect_preset_from_digit_vk(vk)
        {
            return CaptureKeyAction::LockAspectRatio(preset);
        }
    }

    if vk == VK_RETURN.0 || vk == VK_F2.0 {
        if is_screenshot
            && matches!(
                ctx.active_element_tool,
                Some(MarkupTool::Text | MarkupTool::CurvedText)
            )
        {
            return CaptureKeyAction::ReEditSelectedText {
                select_all: vk == VK_F2.0,
            };
        }
        if vk == VK_RETURN.0 {
            return CaptureKeyAction::ConfirmOrCommitUi;
        }
        return CaptureKeyAction::None;
    }

    if !is_screenshot {
        return CaptureKeyAction::None;
    }

    if (vk == VK_DELETE.0 || vk == VK_BACK.0) && has_elem {
        return CaptureKeyAction::DeleteSelectedElement;
    }

    if vk == b'C' as u16 || vk == b'K' as u16 {
        return CaptureKeyAction::CopyPixelColor { alternate: shift };
    }

    if vk == b'B' as u16 {
        return if shift {
            CaptureKeyAction::CycleBeautyShellTheme
        } else {
            CaptureKeyAction::ToggleBeautyShell
        };
    }

    if !shift && (vk == VK_OEM_4.0 || vk == VK_OEM_6.0) {
        let delta = if vk == VK_OEM_4.0 { -1 } else { 1 };
        let in_num = (ctx.is_markup_tool_active && ctx.current_tool == Some(MarkupTool::Number))
            || ctx.active_element_tool == Some(MarkupTool::Number);
        return if in_num {
            CaptureKeyAction::AdjustNumberCounter { delta }
        } else {
            CaptureKeyAction::AdjustCornerRadius { delta }
        };
    }

    if vk == VK_OEM_PLUS.0 || vk == VK_ADD.0 || vk == VK_OEM_MINUS.0 || vk == VK_SUBTRACT.0 {
        let delta = if vk == VK_OEM_PLUS.0 || vk == VK_ADD.0 {
            1
        } else {
            -1
        };
        return CaptureKeyAction::AdjustStrokeWidth { delta };
    }

    // 单键数字 1..7 切换 7 色画笔（彻底消灭旧版 1..9 错号调用！）
    if !shift && (0x31..=0x37).contains(&vk)
        && let Some(col) = preset_color_from_digit_vk(vk)
    {
        return CaptureKeyAction::SelectPresetColor(col);
    }

    // 表驱动工具单键（1:1 对齐 main:CaptureShortcutPolicy.h:945-966）
    if !shift {
        let tool = match vk {
            x if x == b'R' as u16 => Some(MarkupTool::Rectangle),
            x if x == b'O' as u16 => Some(MarkupTool::Ellipse),
            x if x == b'L' as u16 => Some(MarkupTool::Line),
            x if x == b'Q' as u16 => Some(MarkupTool::Arrow),
            x if x == b'P' as u16 => Some(MarkupTool::Pen),
            x if x == b'H' as u16 => Some(MarkupTool::Highlight),
            x if x == b'T' as u16 => Some(MarkupTool::Text),
            x if x == b'N' as u16 => Some(MarkupTool::Number),
            x if x == b'Z' as u16 || x == b'G' as u16 => Some(MarkupTool::Magnifier),
            x if x == b'M' as u16 => Some(MarkupTool::Mosaic),
            x if x == b'E' as u16 || x == b'I' as u16 => Some(MarkupTool::Inpaint),
            _ => None,
        };
        if let Some(t) = tool {
            return CaptureKeyAction::ToggleMarkupTool(t);
        }
    }

    // Shift + 历史选区循环键（已选区状态下 Shift+R 允许继续循环固定选区）
    if shift && ctx.region_cycle_vk != 0 && vk == ctx.region_cycle_vk && !ctx.is_marking {
        return CaptureKeyAction::CycleRegionHistory { newer: true };
    }

    CaptureKeyAction::None
}
