//! 底层鼠标钩子引擎 (`MouseHookEngine`) 与 `#141` 虚拟机/远控注入鼠标策略 (`InjectedMousePolicy`)。
//!
//! 核心防回退不变量：
//! 1. Tools3000 自身补发鼠标事件 (`T3KR` / `T3SC`) 任何策略下均无条件排除，100% 杜绝自环；
//! 2. `#141` `InjectedMousePolicy` (`Auto`/`Always`/`Off`)：
//!    `Auto` 仅在真实虚拟机客机 (VMware/VirtualBox/Hyper-V Virtual/QEMU/KVM/Parallels/Xen/云主机)
//!    或远程桌面会话 (`SM_REMOTESESSION != 0`) 中放行外部注入鼠标，**绝不把开启 WSL2/VBS 的物理机误判为 VM**；
//! 3. 1000Hz `WM_MOUSEMOVE` 热路径直推 `MouseStreamCore`（零堆分配、零 `trimWorkingSet`）。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_REMOTESESSION, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP,
};
use windows::core::PCWSTR;

use crate::arbitrator::{InputArbitrator, MouseSlotDispatchResult, input_context_bits};
use crate::constants::{
    MOUSE_STREAM_FLAG_LCLICK, MOUSE_STREAM_FLAG_MCLICK, MOUSE_STREAM_FLAG_MOVE,
    MOUSE_STREAM_FLAG_RCLICK, TAG_INTERNAL_MOUSE, TAG_SCROLL_CAPTURE_WHEEL,
};
use crate::mouse_stream::{MouseStreamCore, MouseStreamPoint};

/// `#141` 软件模拟注入鼠标事件 (`LLMHF_INJECTED`) 的兼容策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum InjectedMousePolicy {
    /// 自动检测虚拟机客机或远程桌面会话时放行（物理机保持零误触防线）。
    #[default]
    Auto = 0,
    /// 始终放行非本程序自发的外部注入鼠标事件（适用 ToDesk/向日葵/Parsec 物理机被控端等）。
    Always = 1,
    /// 严格仅响应物理硬件鼠标。
    Off = 2,
}

impl InjectedMousePolicy {
    pub fn parse(raw: &str) -> Self {
        let lower: String = raw
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match lower.as_str() {
            "always" | "on" | "true" => Self::Always,
            "off" | "never" | "false" => Self::Off,
            _ => Self::Auto,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Off => "off",
        }
    }

    const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Always,
            2 => Self::Off,
            _ => Self::Auto,
        }
    }
}

/// 单一事实源：判断 `dwExtraInfo` 是否为 Tools3000 自身注入的鼠标事件（无条件排除防自环）。
#[inline]
pub const fn is_internal_synthetic_mouse_extra_info(extra_info: usize) -> bool {
    extra_info == TAG_INTERNAL_MOUSE || extra_info == TAG_SCROLL_CAPTURE_WHEEL
}

/// 纯函数：根据系统 BIOS / 主板标识判断当前是否运行在真实虚拟机客机中。
///
/// 关键防误判红线：Microsoft Hyper-V 仅在 `product` 显式包含 `"virtual"` 时才判定为 VM，
/// 绝不将开启 WSL2 / VBS 的 Surface / 普通物理机误判为虚拟机！
pub fn is_virtual_machine_bios_strings(
    manufacturer: &str,
    product: &str,
    bios_vendor: &str,
) -> bool {
    let mfg = manufacturer.to_ascii_lowercase();
    let prod = product.to_ascii_lowercase();
    let bios = bios_vendor.to_ascii_lowercase();

    const MFG_NEEDLES: &[&str] = &[
        "vmware",
        "innotek",
        "qemu",
        "parallels",
        "xen",
        "bochs",
        "red hat",
        "openstack",
        "bhyve",
        "nutanix",
    ];
    if MFG_NEEDLES.iter().any(|n| mfg.contains(n)) {
        return true;
    }

    const PROD_NEEDLES: &[&str] = &[
        "vmware",
        "virtualbox",
        "virtual machine",
        "kvm",
        "qemu",
        "bochs",
        "parallels",
        "hvm domu",
        "standard pc (q35",
        "standard pc (i440fx",
        "google compute engine",
        "amazon ec2",
    ];
    if PROD_NEEDLES.iter().any(|n| prod.contains(n)) {
        return true;
    }

    const BIOS_NEEDLES: &[&str] = &[
        "vmware",
        "innotek",
        "virtualbox",
        "qemu",
        "seabios",
        "bochs",
        "parallels",
        "xen",
        "ovmf",
    ];
    if BIOS_NEEDLES.iter().any(|n| bios.contains(n)) {
        return true;
    }

    // Microsoft 物理机（如 Surface）的 Manufacturer 为 "Microsoft Corporation"，
    // 只有 ProductName 明确含 "virtual"（如 "Virtual Machine"）才是 Hyper-V 客机。
    if mfg.contains("microsoft") && prod.contains("virtual") {
        return true;
    }

    false
}

fn read_hklm_bios_string(value_name: &str) -> String {
    let subkey: Vec<u16> = OsStr::new(r"HARDWARE\DESCRIPTION\System\BIOS")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let name: Vec<u16> = OsStr::new(value_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut buf = [0u16; 256];
    let mut bytes = ((buf.len() - 1) * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut bytes),
        )
    };
    if status.is_err() || bytes < 2 {
        return String::new();
    }
    let chars = (bytes as usize) / 2;
    let end = buf[..chars.min(buf.len())]
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(chars.min(buf.len()));
    String::from_utf16_lossy(&buf[..end])
}

/// 读取宿主机 BIOS 注册表探测是否运行在真实虚拟机客机中。
pub fn probe_virtual_machine_guest_from_registry() -> bool {
    let mfg = read_hklm_bios_string("SystemManufacturer");
    let prod = read_hklm_bios_string("SystemProductName");
    let bios = read_hklm_bios_string("BIOSVendor");
    is_virtual_machine_bios_strings(&mfg, &prod, &bios)
}

/// 纯函数裁决是否应接受一条携带 `LLMHF_INJECTED` 标志的鼠标事件。
pub const fn should_accept_injected_mouse_event_pure(
    extra_info: usize,
    policy: InjectedMousePolicy,
    is_vm_or_rdp: bool,
    env_allow_injected: bool,
) -> bool {
    if is_internal_synthetic_mouse_extra_info(extra_info) {
        return false;
    }
    if env_allow_injected {
        return true;
    }
    match policy {
        InjectedMousePolicy::Off => false,
        InjectedMousePolicy::Always => true,
        InjectedMousePolicy::Auto => is_vm_or_rdp,
    }
}

/// 鼠标低级钩子事件（与 Win32 `MSLLHOOKSTRUCT` 1:1 字段对齐）。
#[derive(Debug, Clone, Copy, Default)]
pub struct MouseHookEvent {
    pub msg: u32,
    pub x: i32,
    pub y: i32,
    pub mouse_data: u32,
    pub is_injected: bool,
    pub extra_info: usize,
    pub timestamp_ms: u32,
}

pub type MouseInterceptorFn = Arc<dyn Fn(&MouseHookEvent) -> bool + Send + Sync + 'static>;

/// 底层鼠标钩子调度引擎（严格分层拦截槽 + 1000Hz `MouseStreamCore` 零分配推入）。
pub struct MouseHookEngine {
    paused: AtomicBool,
    fullscreen_suspended: AtomicBool,
    policy: AtomicU8,
    vm_detected: AtomicBool,
    vm_probed: AtomicBool,
    vm_override_for_test: AtomicI32,
    overlay_wheel_interceptor: Mutex<Option<MouseInterceptorFn>>,
    hot_zone_interceptor: Mutex<Option<MouseInterceptorFn>>,
    region_drag_interceptor: Mutex<Option<MouseInterceptorFn>>,
    mouse_remap_interceptor: Mutex<Option<MouseInterceptorFn>>,
    pre_interceptor: Mutex<Option<MouseInterceptorFn>>,
    interceptor: Mutex<Option<MouseInterceptorFn>>,
    stream: Option<Arc<MouseStreamCore>>,
    arbitrator: Arc<InputArbitrator>,
}

impl Default for MouseHookEngine {
    fn default() -> Self {
        Self::new(None)
    }
}

impl MouseHookEngine {
    pub fn new(stream: Option<Arc<MouseStreamCore>>) -> Self {
        Self::with_arbitrator(stream, Arc::new(InputArbitrator::default()))
    }

    pub fn with_arbitrator(
        stream: Option<Arc<MouseStreamCore>>,
        arbitrator: Arc<InputArbitrator>,
    ) -> Self {
        Self {
            paused: AtomicBool::new(false),
            fullscreen_suspended: AtomicBool::new(false),
            policy: AtomicU8::new(InjectedMousePolicy::Auto as u8),
            vm_detected: AtomicBool::new(false),
            vm_probed: AtomicBool::new(false),
            vm_override_for_test: AtomicI32::new(-1),
            overlay_wheel_interceptor: Mutex::new(None),
            hot_zone_interceptor: Mutex::new(None),
            region_drag_interceptor: Mutex::new(None),
            mouse_remap_interceptor: Mutex::new(None),
            pre_interceptor: Mutex::new(None),
            interceptor: Mutex::new(None),
            stream,
            arbitrator,
        }
    }

    #[inline]
    pub fn arbitrator(&self) -> &Arc<InputArbitrator> {
        &self.arbitrator
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
        self.arbitrator
            .set_context_bit(input_context_bits::PAUSED, paused);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn set_fullscreen_suspended(&self, suspended: bool) {
        self.fullscreen_suspended.store(suspended, Ordering::Release);
        self.arbitrator
            .set_context_bit(input_context_bits::FULLSCREEN, suspended);
    }

    pub fn is_fullscreen_suspended(&self) -> bool {
        self.fullscreen_suspended.load(Ordering::Acquire)
    }

    pub fn set_injected_mouse_policy(&self, policy: InjectedMousePolicy) {
        self.policy.store(policy as u8, Ordering::Release);
    }

    pub fn injected_mouse_policy(&self) -> InjectedMousePolicy {
        InjectedMousePolicy::from_u8(self.policy.load(Ordering::Acquire))
    }

    /// 供单元测试覆盖虚拟化环境探测结果（传入 `< 0` 恢复真实系统探测）。
    pub fn set_virtual_machine_override_for_testing(&self, override_state: i32) {
        self.vm_override_for_test
            .store(override_state, Ordering::Release);
    }

    pub fn is_virtual_or_remote_environment(&self) -> bool {
        let ov = self.vm_override_for_test.load(Ordering::Acquire);
        if ov >= 0 {
            return ov != 0;
        }
        if unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0 {
            return true;
        }
        if !self.vm_probed.swap(true, Ordering::AcqRel) {
            let detected = probe_virtual_machine_guest_from_registry();
            self.vm_detected.store(detected, Ordering::Release);
        }
        self.vm_detected.load(Ordering::Acquire)
    }

    pub fn should_accept_injected_mouse_event(&self, extra_info: usize) -> bool {
        let env_allow = std::env::var_os("TOOLS3000_ALLOW_INJECTED_MOUSE").is_some();
        let is_vm_or_rdp = match self.injected_mouse_policy() {
            InjectedMousePolicy::Auto => self.is_virtual_or_remote_environment(),
            _ => false,
        };
        should_accept_injected_mouse_event_pure(
            extra_info,
            self.injected_mouse_policy(),
            is_vm_or_rdp,
            env_allow,
        )
    }

    pub fn set_overlay_wheel_interceptor(&self, cb: Option<MouseInterceptorFn>) {
        *self.overlay_wheel_interceptor.lock().unwrap_or_else(|p| p.into_inner()) = cb;
    }

    pub fn set_hot_zone_interceptor(&self, cb: Option<MouseInterceptorFn>) {
        *self.hot_zone_interceptor.lock().unwrap_or_else(|p| p.into_inner()) = cb;
    }

    pub fn set_region_drag_interceptor(&self, cb: Option<MouseInterceptorFn>) {
        *self.region_drag_interceptor.lock().unwrap_or_else(|p| p.into_inner()) = cb;
    }

    pub fn set_mouse_remap_interceptor(&self, cb: Option<MouseInterceptorFn>) {
        *self.mouse_remap_interceptor.lock().unwrap_or_else(|p| p.into_inner()) = cb;
    }

    pub fn set_pre_interceptor(&self, cb: Option<MouseInterceptorFn>) {
        *self.pre_interceptor.lock().unwrap_or_else(|p| p.into_inner()) = cb;
    }

    pub fn set_interceptor(&self, cb: Option<MouseInterceptorFn>) {
        *self.interceptor.lock().unwrap_or_else(|p| p.into_inner()) = cb;
    }

    /// 派发低级鼠标钩子事件；返回 `true` 表示事件已被吞噬消费（不向下游透传）。
    pub fn dispatch_event(&self, event: MouseHookEvent) -> bool {
        if event.is_injected && !self.should_accept_injected_mouse_event(event.extra_info) {
            return false;
        }

        // 1ns 敏感密码窗 / 锁屏 / 休眠 / UI 录键原子位静默
        if self.arbitrator.is_silenced(
            input_context_bits::SENSITIVE_PASSWORD_FIELD
                | input_context_bits::SESSION_LOCKED
                | input_context_bits::POWER_SUSPENDED
                | input_context_bits::UI_RECORDING_HOTKEY,
        ) {
            return false;
        }

        // 独立于暂停/全屏门控的无焦点悬停滚轮槽
        if matches!(event.msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL)
            && let Some(cb) = self
                .overlay_wheel_interceptor
                .lock()
                .ok()
                .and_then(|g| g.clone())
            && cb(&event)
        {
            return true;
        }

        // 独立于手势暂停门控的触发角离散交互槽（跳过 WM_MOUSEMOVE）
        if event.msg != WM_MOUSEMOVE
            && let Some(cb) = self.hot_zone_interceptor.lock().ok().and_then(|g| g.clone())
            && cb(&event)
        {
            return true;
        }

        if self.paused.load(Ordering::Acquire)
            || self.fullscreen_suspended.load(Ordering::Acquire)
            || self
                .arbitrator
                .is_silenced(input_context_bits::PAUSED | input_context_bits::FULLSCREEN)
        {
            return false;
        }

        // 无锁 RCU 10 槽固定优先级仲裁总线分发
        if matches!(
            self.arbitrator.dispatch_mouse_slots(&event),
            MouseSlotDispatchResult::ConsumedBy(_)
        ) {
            return true;
        }

        // 分层拦截器管线：region_drag -> mouse_remap (非移动) -> pre -> gesture interceptor
        if let Some(cb) = self
            .region_drag_interceptor
            .lock()
            .ok()
            .and_then(|g| g.clone())
            && cb(&event)
        {
            return true;
        }
        if event.msg != WM_MOUSEMOVE
            && let Some(cb) = self
                .mouse_remap_interceptor
                .lock()
                .ok()
                .and_then(|g| g.clone())
            && cb(&event)
        {
            return true;
        }
        if let Some(cb) = self.pre_interceptor.lock().ok().and_then(|g| g.clone())
            && cb(&event)
        {
            return true;
        }
        if let Some(cb) = self.interceptor.lock().ok().and_then(|g| g.clone())
            && cb(&event)
        {
            return true;
        }

        // 1000Hz 指针与点击单向零分配写入跨进程输入流（MouseMove=1, Down=2, Up=3, Wheel=4）
        let (stream_kind, btn_or_delta) = match event.msg {
            WM_MOUSEMOVE => (Some(1u32), 0u32),
            WM_LBUTTONDOWN => (Some(2u32), 1u32),
            WM_RBUTTONDOWN => (Some(2u32), 2u32),
            WM_MBUTTONDOWN => (Some(2u32), 3u32),
            WM_LBUTTONUP => (Some(3u32), 1u32),
            WM_RBUTTONUP => (Some(3u32), 2u32),
            WM_MBUTTONUP => (Some(3u32), 3u32),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => (Some(4u32), 0u32),
            _ => (None, 0u32),
        };
        if let Some(kind) = stream_kind {
            let wheel_delta = if kind == 4 {
                ((event.mouse_data >> 16) as i16) as i32
            } else {
                0
            };
            self.arbitrator.emit_stream_event(
                kind,
                btn_or_delta,
                event.x,
                event.y,
                wheel_delta,
                event.timestamp_ms,
            );
        }

        // 1000Hz 鼠标移动与点击直推 SPSC 鼠标流（零堆分配、零 trimWorkingSet）
        if let Some(ref stream) = self.stream {
            let flags = match event.msg {
                WM_MOUSEMOVE => Some(MOUSE_STREAM_FLAG_MOVE),
                WM_LBUTTONDOWN => Some(MOUSE_STREAM_FLAG_LCLICK),
                WM_RBUTTONDOWN => Some(MOUSE_STREAM_FLAG_RCLICK),
                WM_MBUTTONDOWN => Some(MOUSE_STREAM_FLAG_MCLICK),
                _ => None,
            };
            if let Some(f) = flags {
                stream.push_point(MouseStreamPoint {
                    x: event.x,
                    y: event.y,
                    timestamp_ms: event.timestamp_ms,
                    flags: f,
                });
            }
        }

        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bios_vm_detection_never_misclassifies_wsl2_vbs_physical_machines() {
        // 开启 WSL2 / VBS 的物理机（Surface、ThinkPad、ROG）严禁误判为 VM
        assert!(!is_virtual_machine_bios_strings(
            "Microsoft Corporation",
            "Surface Laptop Studio 2",
            "Microsoft Corporation"
        ));
        assert!(!is_virtual_machine_bios_strings(
            "LENOVO",
            "21HM002LCD",
            "LENOVO"
        ));
        assert!(!is_virtual_machine_bios_strings(
            "ASUSTeK COMPUTER INC.",
            "ROG STRIX Z790",
            "American Megatrends Inc."
        ));

        // 真实虚拟机客机必须精准识别
        assert!(is_virtual_machine_bios_strings(
            "Microsoft Corporation",
            "Virtual Machine",
            "Microsoft Corporation"
        ));
        assert!(is_virtual_machine_bios_strings(
            "VMware, Inc.",
            "VMware20,1",
            "Phoenix Technologies LTD"
        ));
        assert!(is_virtual_machine_bios_strings(
            "innotek GmbH",
            "VirtualBox",
            "innotek GmbH"
        ));
        assert!(is_virtual_machine_bios_strings(
            "QEMU",
            "Standard PC (Q35 + ICH9, 2009)",
            "SeaBIOS"
        ));
    }

    #[test]
    fn injected_mouse_policy_auto_always_off_and_self_tags() {
        let engine = MouseHookEngine::new(None);
        engine.set_virtual_machine_override_for_testing(0); // 物理机

        // 自身内部标签任何策略下都必须排除
        for policy in [
            InjectedMousePolicy::Auto,
            InjectedMousePolicy::Always,
            InjectedMousePolicy::Off,
        ] {
            assert!(!should_accept_injected_mouse_event_pure(
                TAG_INTERNAL_MOUSE,
                policy,
                true,
                true
            ));
            assert!(!should_accept_injected_mouse_event_pure(
                TAG_SCROLL_CAPTURE_WHEEL,
                policy,
                true,
                true
            ));
        }

        // Auto 在物理机拦截外部注入，在 VM/RDP 放行外部注入
        assert!(!should_accept_injected_mouse_event_pure(
            0,
            InjectedMousePolicy::Auto,
            false,
            false
        ));
        assert!(should_accept_injected_mouse_event_pure(
            0,
            InjectedMousePolicy::Auto,
            true,
            false
        ));
        assert!(should_accept_injected_mouse_event_pure(
            0,
            InjectedMousePolicy::Always,
            false,
            false
        ));
        assert!(!should_accept_injected_mouse_event_pure(
            0,
            InjectedMousePolicy::Off,
            true,
            false
        ));

        assert_eq!(InjectedMousePolicy::parse("always"), InjectedMousePolicy::Always);
        assert_eq!(InjectedMousePolicy::parse("OFF"), InjectedMousePolicy::Off);
        assert_eq!(InjectedMousePolicy::parse("auto"), InjectedMousePolicy::Auto);
        assert!(!engine.is_virtual_or_remote_environment());
    }
}
