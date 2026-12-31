//! 全仓浮层第三方截屏/录屏捕获可见性（`SetWindowDisplayAffinity`）单一事实源 (`capture_visibility.rs`)。
//!
//! 架构职责：
//! 1. 统一治理 4 类用户可控浮层的捕获可见性策略（当前开发测试阶段全部出厂默认 `false`，即默认允许
//!    第三方截图软件与录屏工具捕获 `WDA_NONE`；开启对应开关后对 DComp 浮层即时热切换至 `WDA_EXCLUDEFROMCAPTURE`）：
//!    - `RecordingIndicator` (`/recording/hideIndicatorInCapture`)：录屏控制条与录制边框；
//!    - `AnnotatorToolbar` (`/capture/hideAnnotatorToolbarInCapture`)：屏幕标注悬浮工具栏（画板笔迹永远保持 `WDA_NONE` 可见）；
//!    - `GestureTrail` (`/capture/hideGestureTrailInCapture`)：鼠标手势轨迹与边缘热区提示；
//!    - `CaptureAndAssist` (`/capture/hideCaptureAndAssistOverlaysInCapture`)：截图覆盖层/工具栏、`binding_popup`、
//!      快捷键提示卡、贴图工具条/菜单/分组条、按键回显 Keycast、Toast 与粘贴队列；
//! 2. 算法刚需窗（长截图防自拍红框/控制条、HDR/静态桌面 1x1 唤醒窗）不纳入此开关，永远保持硬件隐身；
//! 3. 维护活跃浮窗分类注册表，收到设置变更广播时 0 重启即时重刷全部已打开浮层的 `SetWindowDisplayAffinity`。

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::Value;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

use crate::native_win::apply_display_affinity;

/// 4 类用户可控浮层防捕获分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OverlayCaptureVisibilityCategory {
    /// 1. 录屏控制条与录制边框 (`/recording/hideIndicatorInCapture`)
    RecordingIndicator,
    /// 2. 屏幕标注悬浮工具栏与悬停提示 (`/capture/hideAnnotatorToolbarInCapture`，画板笔迹永远可见)
    AnnotatorToolbar,
    /// 3. 鼠标手势轨迹与边缘热区提示 (`/capture/hideGestureTrailInCapture`)
    GestureTrail,
    /// 4. 截图界面与辅助浮层 (`/capture/hideCaptureAndAssistOverlaysInCapture`)
    CaptureAndAssist,
}

const BIT_RECORDING_INDICATOR: u8 = 1 << 0;
const BIT_ANNOTATOR_TOOLBAR: u8 = 1 << 1;
const BIT_GESTURE_TRAIL: u8 = 1 << 2;
const BIT_CAPTURE_AND_ASSIST: u8 = 1 << 3;

/// 全仓 4 类浮层防捕获策略快照（开发测试期全量默认 `false` = 允许第三方截屏/录屏捕获）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OverlayCaptureVisibilityPolicy {
    pub hide_recording_indicator: bool,
    pub hide_annotator_toolbar: bool,
    pub hide_gesture_trail: bool,
    pub hide_capture_and_assist: bool,
}

impl OverlayCaptureVisibilityPolicy {
    #[inline]
    pub const fn to_bits(self) -> u8 {
        let mut b = 0u8;
        if self.hide_recording_indicator {
            b |= BIT_RECORDING_INDICATOR;
        }
        if self.hide_annotator_toolbar {
            b |= BIT_ANNOTATOR_TOOLBAR;
        }
        if self.hide_gesture_trail {
            b |= BIT_GESTURE_TRAIL;
        }
        if self.hide_capture_and_assist {
            b |= BIT_CAPTURE_AND_ASSIST;
        }
        b
    }

    #[inline]
    pub const fn from_bits(bits: u8) -> Self {
        Self {
            hide_recording_indicator: (bits & BIT_RECORDING_INDICATOR) != 0,
            hide_annotator_toolbar: (bits & BIT_ANNOTATOR_TOOLBAR) != 0,
            hide_gesture_trail: (bits & BIT_GESTURE_TRAIL) != 0,
            hide_capture_and_assist: (bits & BIT_CAPTURE_AND_ASSIST) != 0,
        }
    }

    #[inline]
    pub const fn should_exclude(self, category: OverlayCaptureVisibilityCategory) -> bool {
        match category {
            OverlayCaptureVisibilityCategory::RecordingIndicator => self.hide_recording_indicator,
            OverlayCaptureVisibilityCategory::AnnotatorToolbar => self.hide_annotator_toolbar,
            OverlayCaptureVisibilityCategory::GestureTrail => self.hide_gesture_trail,
            OverlayCaptureVisibilityCategory::CaptureAndAssist => self.hide_capture_and_assist,
        }
    }

    /// 从完整 `config.json` 根对象解析 4 类防捕获策略（缺失字段统一默认 `false`）。
    pub fn from_config_root(root: &Value) -> Self {
        let rec = root.get("recording");
        let cap = root.get("capture");
        Self {
            hide_recording_indicator: rec
                .and_then(|o| o.get("hideIndicatorInCapture"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            hide_annotator_toolbar: cap
                .and_then(|o| o.get("hideAnnotatorToolbarInCapture"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            hide_gesture_trail: cap
                .and_then(|o| o.get("hideGestureTrailInCapture"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            hide_capture_and_assist: cap
                .and_then(|o| o.get("hideCaptureAndAssistOverlaysInCapture"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }
}

static POLICY_BITS: AtomicU8 = AtomicU8::new(0);
static POLICY_HYDRATED: AtomicBool = AtomicBool::new(false);

fn active_windows() -> &'static Mutex<HashMap<usize, OverlayCaptureVisibilityCategory>> {
    static INST: OnceLock<Mutex<HashMap<usize, OverlayCaptureVisibilityCategory>>> =
        OnceLock::new();
    INST.get_or_init(|| Mutex::new(HashMap::new()))
}

fn ensure_hydrated() {
    if POLICY_HYDRATED.load(Ordering::Acquire) {
        return;
    }
    if cfg!(test) {
        POLICY_HYDRATED.store(true, Ordering::Release);
        return;
    }
    let root = crate::capture::live_window::prefs_io::load_capture_config_root();
    let policy = OverlayCaptureVisibilityPolicy::from_config_root(&root);
    POLICY_BITS.store(policy.to_bits(), Ordering::Release);
    POLICY_HYDRATED.store(true, Ordering::Release);
}

/// 读取当前生效的 4 类浮层防捕获策略快照（O(1) 原子读，零读盘阻塞）。
#[inline]
pub fn current_policy() -> OverlayCaptureVisibilityPolicy {
    ensure_hydrated();
    OverlayCaptureVisibilityPolicy::from_bits(POLICY_BITS.load(Ordering::Acquire))
}

/// 查询指定分类当前是否应开启硬件防捕获 (`WDA_EXCLUDEFROMCAPTURE`)。
#[inline]
pub fn should_exclude_from_capture(category: OverlayCaptureVisibilityCategory) -> bool {
    current_policy().should_exclude(category)
}

/// 对目标浮窗应用对应分类的显示亲和性并登记至热更新表（隐藏/销毁自动清理）。
pub fn apply_category_display_affinity(hwnd: HWND, category: OverlayCaptureVisibilityCategory) {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return;
    }
    let raw = hwnd.0 as usize;
    if let Ok(mut map) = active_windows().lock() {
        map.insert(raw, category);
    }
    apply_display_affinity(hwnd, should_exclude_from_capture(category));
}

/// 窗口销毁时从活跃防捕获登记表移除句柄。
pub fn unregister_window(hwnd_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    if let Ok(mut map) = active_windows().lock() {
        map.remove(&hwnd_raw);
    }
}

/// 更新进程级防捕获策略并立即热刷全部存活浮窗与独立线程手势窗的 `SetWindowDisplayAffinity`。
pub fn set_policy_and_reapply(policy: OverlayCaptureVisibilityPolicy) {
    POLICY_BITS.store(policy.to_bits(), Ordering::Release);
    POLICY_HYDRATED.store(true, Ordering::Release);
    reapply_all_registered_windows(policy);
}

/// 从磁盘最新配置刷新策略并热刷全部存活浮窗（`capture.toolbarConfigChanged` 广播或配置变更后调用）。
pub fn apply_from_ipc_payload(payload: &Value) {
    crate::capture::live_window::prefs_io::invalidate_capture_config_cache();
    let mut next = if let Some(vis) = payload.get("overlayCaptureVisibility") {
        let mut base = current_policy();
        if let Some(b) = vis.get("hideIndicatorInCapture").and_then(Value::as_bool) {
            base.hide_recording_indicator = b;
        }
        if let Some(b) = vis
            .get("hideAnnotatorToolbarInCapture")
            .and_then(Value::as_bool)
        {
            base.hide_annotator_toolbar = b;
        }
        if let Some(b) = vis.get("hideGestureTrailInCapture").and_then(Value::as_bool) {
            base.hide_gesture_trail = b;
        }
        if let Some(b) = vis
            .get("hideCaptureAndAssistOverlaysInCapture")
            .and_then(Value::as_bool)
        {
            base.hide_capture_and_assist = b;
        }
        base
    } else {
        let root = crate::capture::live_window::prefs_io::load_capture_config_root();
        OverlayCaptureVisibilityPolicy::from_config_root(&root)
    };
    if let Some(b) = payload
        .get("hideAnnotatorToolbarInCapture")
        .and_then(Value::as_bool)
    {
        next.hide_annotator_toolbar = b;
    }
    if let Some(b) = payload
        .get("hideGestureTrailInCapture")
        .and_then(Value::as_bool)
    {
        next.hide_gesture_trail = b;
    }
    if let Some(b) = payload
        .get("hideCaptureAndAssistOverlaysInCapture")
        .and_then(Value::as_bool)
    {
        next.hide_capture_and_assist = b;
    }
    set_policy_and_reapply(next);
}

fn reapply_all_registered_windows(policy: OverlayCaptureVisibilityPolicy) {
    let entries: Vec<(usize, OverlayCaptureVisibilityCategory)> = active_windows()
        .lock()
        .map(|mut map| {
            map.retain(|&raw, _| {
                let h = HWND(raw as *mut c_void);
                !h.0.is_null() && unsafe { IsWindow(Some(h)).as_bool() }
            });
            map.iter().map(|(&k, &v)| (k, v)).collect()
        })
        .unwrap_or_default();

    for (raw, cat) in entries {
        let h = HWND(raw as *mut c_void);
        if unsafe { IsWindow(Some(h)).as_bool() } {
            apply_display_affinity(h, policy.should_exclude(cat));
        }
    }
    crate::overlays::gesture_hotzone::GestureRenderEngine::global().refresh_display_affinity();
}

#[cfg(test)]
pub fn reset_policy_for_test(policy: OverlayCaptureVisibilityPolicy) {
    POLICY_BITS.store(policy.to_bits(), Ordering::Release);
    POLICY_HYDRATED.store(true, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn default_policy_allows_third_party_capture_for_all_four_categories() {
        let p = OverlayCaptureVisibilityPolicy::default();
        assert!(!p.should_exclude(OverlayCaptureVisibilityCategory::RecordingIndicator));
        assert!(!p.should_exclude(OverlayCaptureVisibilityCategory::AnnotatorToolbar));
        assert!(!p.should_exclude(OverlayCaptureVisibilityCategory::GestureTrail));
        assert!(!p.should_exclude(OverlayCaptureVisibilityCategory::CaptureAndAssist));
        assert_eq!(OverlayCaptureVisibilityPolicy::from_bits(p.to_bits()), p);
    }

    #[test]
    fn parses_config_root_and_bitmask_roundtrips_orthogonally() {
        let cfg = json!({
            "recording": { "hideIndicatorInCapture": true },
            "capture": {
                "hideAnnotatorToolbarInCapture": false,
                "hideGestureTrailInCapture": true,
                "hideCaptureAndAssistOverlaysInCapture": true
            }
        });
        let p = OverlayCaptureVisibilityPolicy::from_config_root(&cfg);
        assert!(p.hide_recording_indicator);
        assert!(!p.hide_annotator_toolbar);
        assert!(p.hide_gesture_trail);
        assert!(p.hide_capture_and_assist);
        assert_eq!(OverlayCaptureVisibilityPolicy::from_bits(p.to_bits()), p);
    }
}
