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
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use arc_swap::ArcSwapOption;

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
    MOUSE_STREAM_FLAG_RCLICK, TAG_INTERNAL_MOUSE, TAG_REMAPPER_OUTPUT, TAG_SCROLL_CAPTURE_WHEEL,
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

/// 将低级鼠标消息分类为跨进程 Channel 2 SHM 鼠标流 `(event_kind, vk_or_button)`。
///
/// 规则：
/// - 无条件跳过 `TAG_INTERNAL_MOUSE`、`TAG_SCROLL_CAPTURE_WHEEL` 与 `TAG_REMAPPER_OUTPUT`，
///   防止手势取消回放右键、映射输出及长截图滚动触发 Keycast 鼠标回显误闪；
/// - `kind=4` 中用 `vk_or_button=0` 表示纵向 `WM_MOUSEWHEEL`、`1` 表示横向 `WM_MOUSEHWHEEL`，
///   在不改动 32B `InputStreamSlot` ABI 的前提下彻底杜绝横向滚轮误报上滑/下滑。
#[inline]
pub const fn classify_mouse_stream_event(msg: u32, extra_info: usize) -> Option<(u32, u32)> {
    if is_internal_synthetic_mouse_extra_info(extra_info) || extra_info == TAG_REMAPPER_OUTPUT {
        return None;
    }
    match msg {
        WM_MOUSEMOVE => Some((1u32, 0u32)),
        WM_LBUTTONDOWN => Some((2u32, 1u32)),
        WM_RBUTTONDOWN => Some((2u32, 2u32)),
        WM_MBUTTONDOWN => Some((2u32, 3u32)),
        WM_LBUTTONUP => Some((3u32, 1u32)),
        WM_RBUTTONUP => Some((3u32, 2u32)),
        WM_MBUTTONUP => Some((3u32, 3u32)),
        WM_MOUSEWHEEL => Some((4u32, 0u32)),
        WM_MOUSEHWHEEL => Some((4u32, 1u32)),
        _ => None,
    }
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

#[cfg(test)]
static BIOS_REGISTRY_PROBE_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// 读取宿主机 BIOS 注册表探测是否运行在真实虚拟机客机中（进程生命周期内 `OnceLock` 仅探测一次，热路径零注册表开销）。
pub fn probe_virtual_machine_guest_from_registry() -> bool {
    static VM_GUEST_CACHE: OnceLock<bool> = OnceLock::new();
    *VM_GUEST_CACHE.get_or_init(|| {
        #[cfg(test)]
        BIOS_REGISTRY_PROBE_CALLS.fetch_add(1, Ordering::Relaxed);
        let mfg = read_hklm_bios_string("SystemManufacturer");
        let prod = read_hklm_bios_string("SystemProductName");
        let bios = read_hklm_bios_string("BIOSVendor");
        is_virtual_machine_bios_strings(&mfg, &prod, &bios)
    })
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
///
/// 热路径零锁快车道：每个拦截槽均配备 `AtomicBool` 活跃位（未注册槽 1ns 短路 0 互斥锁），
/// 主业务拦截优先走 `InputArbitrator` 无锁 RCU 10 槽表。
pub struct MouseHookEngine {
    paused: AtomicBool,
    fullscreen_suspended: AtomicBool,
    policy: AtomicU8,
    vm_override_for_test: AtomicI32,
    has_overlay_wheel: AtomicBool,
    has_hot_zone: AtomicBool,
    has_region_drag: AtomicBool,
    has_mouse_remap: AtomicBool,
    has_pre_interceptor: AtomicBool,
    has_interceptor: AtomicBool,
    overlay_wheel_interceptor: ArcSwapOption<MouseInterceptorFn>,
    hot_zone_interceptor: ArcSwapOption<MouseInterceptorFn>,
    region_drag_interceptor: ArcSwapOption<MouseInterceptorFn>,
    mouse_remap_interceptor: ArcSwapOption<MouseInterceptorFn>,
    pre_interceptor: ArcSwapOption<MouseInterceptorFn>,
    interceptor: ArcSwapOption<MouseInterceptorFn>,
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
            vm_override_for_test: AtomicI32::new(-1),
            has_overlay_wheel: AtomicBool::new(false),
            has_hot_zone: AtomicBool::new(false),
            has_region_drag: AtomicBool::new(false),
            has_mouse_remap: AtomicBool::new(false),
            has_pre_interceptor: AtomicBool::new(false),
            has_interceptor: AtomicBool::new(false),
            overlay_wheel_interceptor: ArcSwapOption::empty(),
            hot_zone_interceptor: ArcSwapOption::empty(),
            region_drag_interceptor: ArcSwapOption::empty(),
            mouse_remap_interceptor: ArcSwapOption::empty(),
            pre_interceptor: ArcSwapOption::empty(),
            interceptor: ArcSwapOption::empty(),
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
        probe_virtual_machine_guest_from_registry()
    }

    pub fn should_accept_injected_mouse_event(&self, extra_info: usize) -> bool {
        static ENV_ALLOW: OnceLock<bool> = OnceLock::new();
        let env_allow = *ENV_ALLOW
            .get_or_init(|| std::env::var_os("TOOLS3000_ALLOW_INJECTED_MOUSE").is_some());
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
        let active = cb.is_some();
        self.overlay_wheel_interceptor.store(cb.map(Arc::new));
        self.has_overlay_wheel.store(active, Ordering::Release);
    }

    pub fn set_hot_zone_interceptor(&self, cb: Option<MouseInterceptorFn>) {
        let active = cb.is_some();
        self.hot_zone_interceptor.store(cb.map(Arc::new));
        self.has_hot_zone.store(active, Ordering::Release);
    }

    pub fn set_region_drag_interceptor(&self, cb: Option<MouseInterceptorFn>) {
        let active = cb.is_some();
        self.region_drag_interceptor.store(cb.map(Arc::new));
        self.has_region_drag.store(active, Ordering::Release);
    }

    pub fn set_mouse_remap_interceptor(&self, cb: Option<MouseInterceptorFn>) {
        let active = cb.is_some();
        self.mouse_remap_interceptor.store(cb.map(Arc::new));
        self.has_mouse_remap.store(active, Ordering::Release);
    }

    pub fn set_pre_interceptor(&self, cb: Option<MouseInterceptorFn>) {
        let active = cb.is_some();
        self.pre_interceptor.store(cb.map(Arc::new));
        self.has_pre_interceptor.store(active, Ordering::Release);
    }

    pub fn set_interceptor(&self, cb: Option<MouseInterceptorFn>) {
        let active = cb.is_some();
        self.interceptor.store(cb.map(Arc::new));
        self.has_interceptor.store(active, Ordering::Release);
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

        // 独立于暂停/全屏门控的无焦点悬停滚轮槽（未注册时 1ns 原子读 0 锁跳过）
        if matches!(event.msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL)
            && self.has_overlay_wheel.load(Ordering::Acquire)
            && let Some(cb) = self.overlay_wheel_interceptor.load().as_deref()
            && cb(&event)
        {
            return true;
        }

        // 独立于手势暂停门控的触发角离散交互槽（跳过 1000Hz WM_MOUSEMOVE，未注册 0 锁跳过）
        if event.msg != WM_MOUSEMOVE
            && self.has_hot_zone.load(Ordering::Acquire)
            && let Some(cb) = self.hot_zone_interceptor.load().as_deref()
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

        // 无锁 RCU 10 槽固定优先级仲裁总线分发（主业务拦截全走此无锁通道）
        if matches!(
            self.arbitrator.dispatch_mouse_slots(&event),
            MouseSlotDispatchResult::ConsumedBy(_)
        ) {
            return true;
        }

        // 兼容分层拦截器管线：全部采用 AtomicBool 1ns 短路 + ArcSwapOption 无锁读取
        if self.has_region_drag.load(Ordering::Acquire)
            && let Some(cb) = self.region_drag_interceptor.load().as_deref()
            && cb(&event)
        {
            return true;
        }
        if event.msg != WM_MOUSEMOVE
            && self.has_mouse_remap.load(Ordering::Acquire)
            && let Some(cb) = self.mouse_remap_interceptor.load().as_deref()
            && cb(&event)
        {
            return true;
        }
        if self.has_pre_interceptor.load(Ordering::Acquire)
            && let Some(cb) = self.pre_interceptor.load().as_deref()
            && cb(&event)
        {
            return true;
        }
        if self.has_interceptor.load(Ordering::Acquire)
            && let Some(cb) = self.interceptor.load().as_deref()
            && cb(&event)
        {
            return true;
        }

        // 1000Hz 指针与点击单向零分配写入跨进程输入流（跳过内部回放/映射包；kind=4 以 0=纵向/1=横向区分滚轮）
        if let Some((kind, btn_or_axis)) =
            classify_mouse_stream_event(event.msg, event.extra_info)
        {
            let wheel_delta = if kind == 4 {
                ((event.mouse_data >> 16) as i16) as i32
            } else {
                0
            };
            self.arbitrator.emit_stream_event(
                kind,
                btn_or_axis,
                event.x,
                event.y,
                wheel_delta,
                event.timestamp_ms,
            );
        }

        // 1000Hz 鼠标移动与点击直推 SPSC 鼠标流（零堆分配、零 trimWorkingSet）
        if let Some(ref stream) = self.stream
            && !is_internal_synthetic_mouse_extra_info(event.extra_info)
            && event.extra_info != TAG_REMAPPER_OUTPUT
        {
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

// ── 独立高优先级低级键鼠钩子输入线程 (`DedicatedInputHookThread`) ─────────────
// 严格对齐原版 `src/core/hotkey/MouseHook.cpp` 架构红线：
// 1. `WH_MOUSE_LL` / `WH_KEYBOARD_LL` 绝不挂载在主 UI / 托盘 / 剪贴板消息循环线程上，
//    彻底杜绝主线程重任务触发 `LowLevelHooksTimeout (300ms)` 导致的卡顿与静默脱钩；
// 2. 独立 OS 线程设为 `THREAD_PRIORITY_TIME_CRITICAL`，仅运行纯净 `GetMessageW` 泵；
// 3. 热路径通过 `AtomicPtr<LockFreeHookTarget>` + `HOOK_ACTIVE_CALLS` 无锁分派，0 锁 0 堆分配；
// 4. 集中收口于 `t3k-hooks`，同时受 Rule-R1（零阻塞）与 Rule-R8（全局唯一钩子）静态门禁永久守护。

struct LockFreeHookTarget {
    keyboard: Arc<crate::keyboard_hook::KeyboardHookEngine>,
    mouse: Arc<MouseHookEngine>,
}

static DEDICATED_HOOK_TARGET_PTR: std::sync::atomic::AtomicPtr<LockFreeHookTarget> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
static DEDICATED_HOOK_ACTIVE_CALLS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);
static DEDICATED_HOOK_DISPATCH_ENABLED: AtomicBool = AtomicBool::new(false);
static DEDICATED_KB_HHOOK_RAW: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);
static DEDICATED_MOUSE_HHOOK_RAW: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);

struct DedicatedHookActiveCallGuard;

impl DedicatedHookActiveCallGuard {
    #[inline]
    fn enter() -> Self {
        DEDICATED_HOOK_ACTIVE_CALLS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for DedicatedHookActiveCallGuard {
    #[inline]
    fn drop(&mut self) {
        DEDICATED_HOOK_ACTIVE_CALLS.fetch_sub(1, Ordering::Release);
    }
}

/// 解析 `WH_MOUSE_LL` 事件单调时间戳：优先消费内核 `MSLLHOOKSTRUCT.time`，
/// 仅当内核字段为 `0`（极少数虚拟鼠标驱动）时回退 `GetTickCount64()` 低 32 位；
/// 严禁在无消息队消费的独立钩子线程上调用 `GetMessageTime()`（否则时间戳永久冻结为常量，
/// 会直接导致 `Alt+拖拽` 8ms/4ms 节流 100% 丢弃所有移动事件，并破坏划词双击与摇晃寻光标计时）。
#[inline]
pub const fn resolve_low_level_mouse_timestamp_ms(
    kernel_time_ms: u32,
    fallback_tick_ms: u32,
) -> u32 {
    if kernel_time_ms != 0 {
        kernel_time_ms
    } else {
        fallback_tick_ms
    }
}

unsafe extern "system" fn dedicated_low_level_keyboard_proc(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use crate::constants::{
        APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN,
    };
    use crate::keyboard_hook::{KeyboardDispatchOutcome, KeyboardHookEvent};
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, HHOOK, KBDLLHOOKSTRUCT, KF_UP, LLKHF_ALTDOWN, LLKHF_INJECTED, WM_KEYUP,
        WM_SYSKEYUP,
    };

    if code >= 0
        && lparam.0 != 0
        && DEDICATED_HOOK_DISPATCH_ENABLED.load(Ordering::Acquire)
    {
        let _guard = DedicatedHookActiveCallGuard::enter();
        let ptr = DEDICATED_HOOK_TARGET_PTR.load(Ordering::Acquire);
        if !ptr.is_null() {
            let target = unsafe { &*ptr };
            let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let msg = wparam.0 as u32;
            let is_key_up = msg == WM_KEYUP || msg == WM_SYSKEYUP || (info.flags.0 & KF_UP) != 0;
            let is_injected = (info.flags.0 & LLKHF_INJECTED.0) != 0;
            let mut live_mod = 0u8;
            unsafe {
                if (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0 {
                    live_mod |= APP_MOD_MASK_CTRL;
                }
                if (GetAsyncKeyState(0x12) as u16 & 0x8000) != 0
                    || (info.flags.0 & LLKHF_ALTDOWN.0) != 0
                {
                    live_mod |= APP_MOD_MASK_ALT;
                }
                if (GetAsyncKeyState(0x10) as u16 & 0x8000) != 0 {
                    live_mod |= APP_MOD_MASK_SHIFT;
                }
                if ((GetAsyncKeyState(0x5B) as u16 & 0x8000) != 0)
                    || ((GetAsyncKeyState(0x5C) as u16 & 0x8000) != 0)
                {
                    live_mod |= APP_MOD_MASK_WIN;
                }
            }
            let ev = KeyboardHookEvent {
                vk_code: info.vkCode,
                scan_code: info.scanCode,
                is_key_up,
                is_injected,
                extra_info: info.dwExtraInfo,
                now_tick_ms: unsafe { GetTickCount64() },
                live_logical_mod_mask: live_mod,
                ll_flags: info.flags.0,
            };
            let outcome = target.keyboard.dispatch_event(ev);
            if matches!(
                outcome,
                KeyboardDispatchOutcome::ConsumedByNativeCapture
                    | KeyboardDispatchOutcome::ConsumedByRemoteMaster
                    | KeyboardDispatchOutcome::ConsumedByRemapper
                    | KeyboardDispatchOutcome::ConsumedByArbitrator(_)
                    | KeyboardDispatchOutcome::ConsumedByHotkey(_)
            ) {
                return windows::Win32::Foundation::LRESULT(1);
            }
        }
    }
    let hk = DEDICATED_KB_HHOOK_RAW.load(Ordering::Relaxed);
    let hhook = (hk != 0).then_some(HHOOK(hk as *mut std::ffi::c_void));
    unsafe { CallNextHookEx(hhook, code, wparam, lparam) }
}

unsafe extern "system" fn dedicated_low_level_mouse_proc(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, HHOOK, LLMHF_INJECTED, MSLLHOOKSTRUCT,
    };

    if code >= 0
        && lparam.0 != 0
        && DEDICATED_HOOK_DISPATCH_ENABLED.load(Ordering::Acquire)
    {
        let _guard = DedicatedHookActiveCallGuard::enter();
        let ptr = DEDICATED_HOOK_TARGET_PTR.load(Ordering::Acquire);
        if !ptr.is_null() {
            let target = unsafe { &*ptr };
            let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            let ev = MouseHookEvent {
                msg: wparam.0 as u32,
                x: info.pt.x,
                y: info.pt.y,
                mouse_data: info.mouseData,
                is_injected: (info.flags & LLMHF_INJECTED) != 0,
                extra_info: info.dwExtraInfo,
                timestamp_ms: resolve_low_level_mouse_timestamp_ms(
                    info.time,
                    unsafe { GetTickCount64() } as u32,
                ),
            };
            if target.mouse.dispatch_event(ev) {
                return windows::Win32::Foundation::LRESULT(1);
            }
        }
    }
    let hk = DEDICATED_MOUSE_HHOOK_RAW.load(Ordering::Relaxed);
    let hhook = (hk != 0).then_some(HHOOK(hk as *mut std::ffi::c_void));
    unsafe { CallNextHookEx(hhook, code, wparam, lparam) }
}

/// 独立高优先级低级键鼠钩子输入线程 (`THREAD_PRIORITY_TIME_CRITICAL`)。
pub struct DedicatedInputHookThread {
    keyboard: Arc<crate::keyboard_hook::KeyboardHookEngine>,
    mouse: Arc<MouseHookEngine>,
    thread_id: Arc<std::sync::atomic::AtomicU32>,
    join_handle: Option<std::thread::JoinHandle<()>>,
    retired_target: *mut LockFreeHookTarget,
    probe_event_raw: isize,
    probe_seq: AtomicU64,
    probe_ack_seq: Arc<AtomicU64>,
}

// SAFETY: `retired_target` 仅在输入线程彻底停止退出且 `DEDICATED_HOOK_ACTIVE_CALLS == 0` 后回收。
unsafe impl Send for DedicatedInputHookThread {}

impl DedicatedInputHookThread {
    fn spawn_hook_thread(
        keyboard: Arc<crate::keyboard_hook::KeyboardHookEngine>,
        mouse: Arc<MouseHookEngine>,
        probe_event_raw: isize,
        probe_ack_seq: Arc<AtomicU64>,
    ) -> Result<
        (
            Arc<std::sync::atomic::AtomicU32>,
            std::thread::JoinHandle<()>,
            *mut LockFreeHookTarget,
        ),
        String,
    > {
        use windows::Win32::Foundation::{CloseHandle, HANDLE, HINSTANCE};
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::System::SystemInformation::GetTickCount64;
        use windows::Win32::System::Threading::{
            CreateEventW, GetCurrentThread, GetCurrentThreadId, SetEvent, SetThreadPriority,
            THREAD_PRIORITY_TIME_CRITICAL, WaitForSingleObject,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, HHOOK, MSG, SetWindowsHookExW, TranslateMessage,
            UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
        };

        let target_box = Box::new(LockFreeHookTarget {
            keyboard: Arc::clone(&keyboard),
            mouse,
        });
        let target_ptr = Box::into_raw(target_box);
        let prev = DEDICATED_HOOK_TARGET_PTR.swap(target_ptr, Ordering::SeqCst);
        if !prev.is_null() && DEDICATED_HOOK_ACTIVE_CALLS.load(Ordering::SeqCst) == 0 {
            unsafe {
                drop(Box::from_raw(prev));
            }
        }
        DEDICATED_HOOK_DISPATCH_ENABLED.store(true, Ordering::Release);

        struct ReadyEventGuard(HANDLE);
        impl Drop for ReadyEventGuard {
            fn drop(&mut self) {
                if !self.0.is_invalid() && !self.0.0.is_null() {
                    unsafe {
                        let _ = CloseHandle(self.0);
                    }
                    self.0 = HANDLE::default();
                }
            }
        }

        let ready_ev = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map_err(|e| format!("CreateEventW 失败: {e}"))?;
        let ready_guard = ReadyEventGuard(ready_ev);
        let ready_raw = ready_guard.0.0 as usize;
        let thread_id = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let tid_bg = Arc::clone(&thread_id);
        let ack_bg = Arc::clone(&probe_ack_seq);

        let handle = match std::thread::Builder::new()
            .name("t3k-ll-input-hook".to_string())
            .spawn(move || unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
                tid_bg.store(GetCurrentThreadId(), Ordering::Release);

                let hinst = GetModuleHandleW(PCWSTR::null())
                    .ok()
                    .map(|m| HINSTANCE(m.0));
                match SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(dedicated_low_level_keyboard_proc),
                    hinst,
                    0,
                ) {
                    Ok(hk) => DEDICATED_KB_HHOOK_RAW.store(hk.0 as isize, Ordering::Release),
                    Err(err) => {
                        t3k_logging::t3k_error!("独立输入线程安装 WH_KEYBOARD_LL 失败: {err}")
                    }
                }
                match SetWindowsHookExW(
                    WH_MOUSE_LL,
                    Some(dedicated_low_level_mouse_proc),
                    hinst,
                    0,
                ) {
                    Ok(hk) => DEDICATED_MOUSE_HHOOK_RAW.store(hk.0 as isize, Ordering::Release),
                    Err(err) => {
                        t3k_logging::t3k_error!("独立输入线程安装 WH_MOUSE_LL 失败: {err}")
                    }
                }

                let _ = SetEvent(HANDLE(ready_raw as *mut std::ffi::c_void));

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.hwnd.0.is_null()
                        && msg.message == crate::constants::WM_KEYBOARD_HOOK_HEALTH_PROBE
                    {
                        ack_bg.store(msg.wParam.0 as u64, Ordering::Release);
                        if probe_event_raw != 0 {
                            let _ = SetEvent(HANDLE(probe_event_raw as *mut std::ffi::c_void));
                        }
                        continue;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                let kb = DEDICATED_KB_HHOOK_RAW.swap(0, Ordering::AcqRel);
                if kb != 0 {
                    let _ = UnhookWindowsHookEx(HHOOK(kb as *mut std::ffi::c_void));
                }
                let ms = DEDICATED_MOUSE_HHOOK_RAW.swap(0, Ordering::AcqRel);
                if ms != 0 {
                    let _ = UnhookWindowsHookEx(HHOOK(ms as *mut std::ffi::c_void));
                }
                tid_bg.store(0, Ordering::Release);
            }) {
            Ok(h) => h,
            Err(e) => {
                DEDICATED_HOOK_DISPATCH_ENABLED.store(false, Ordering::Release);
                if DEDICATED_HOOK_TARGET_PTR
                    .compare_exchange(
                        target_ptr,
                        std::ptr::null_mut(),
                        Ordering::SeqCst,
                        Ordering::Relaxed,
                    )
                    .is_ok()
                    && DEDICATED_HOOK_ACTIVE_CALLS.load(Ordering::SeqCst) == 0
                {
                    unsafe {
                        drop(Box::from_raw(target_ptr));
                    }
                }
                drop(ready_guard);
                return Err(format!("启动独立输入钩子线程失败: {e}"));
            }
        };

        unsafe {
            let _ = WaitForSingleObject(ready_guard.0, 3_000);
        }
        drop(ready_guard);

        keyboard
            .health_tracker()
            .record_install(unsafe { GetTickCount64() });

        Ok((thread_id, handle, target_ptr))
    }

    /// 启动独立 `THREAD_PRIORITY_TIME_CRITICAL` 线程安装 `WH_KEYBOARD_LL` 与 `WH_MOUSE_LL`。
    pub fn start(
        keyboard: Arc<crate::keyboard_hook::KeyboardHookEngine>,
        mouse: Arc<MouseHookEngine>,
    ) -> Result<Self, String> {
        use windows::Win32::System::Threading::CreateEventW;

        let probe_ev = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map(|h| h.0 as isize)
            .unwrap_or(0);
        let probe_ack_seq = Arc::new(AtomicU64::new(0));
        let (thread_id, handle, target_ptr) = Self::spawn_hook_thread(
            Arc::clone(&keyboard),
            Arc::clone(&mouse),
            probe_ev,
            Arc::clone(&probe_ack_seq),
        )?;

        let kb_ok = DEDICATED_KB_HHOOK_RAW.load(Ordering::Acquire) != 0;
        let ms_ok = DEDICATED_MOUSE_HHOOK_RAW.load(Ordering::Acquire) != 0;
        t3k_logging::t3k_info!(
            "全局独立高优先级输入线程已启动 (THREAD_PRIORITY_TIME_CRITICAL, kb_hook={}, mouse_hook={}, tid={})",
            kb_ok,
            ms_ok,
            thread_id.load(Ordering::Acquire)
        );

        Ok(Self {
            keyboard,
            mouse,
            thread_id,
            join_handle: Some(handle),
            retired_target: target_ptr,
            probe_event_raw: probe_ev,
            probe_seq: AtomicU64::new(0),
            probe_ack_seq,
        })
    }

    #[inline]
    pub fn is_keyboard_hook_installed(&self) -> bool {
        DEDICATED_KB_HHOOK_RAW.load(Ordering::Acquire) != 0
    }

    #[inline]
    pub fn thread_id(&self) -> u32 {
        self.thread_id.load(Ordering::Acquire)
    }

    #[inline]
    pub fn reinstall_count(&self) -> u64 {
        self.keyboard.health_tracker().reinstall_count()
    }

    /// 无损重装独立低级键鼠钩子线程，完整保留 `KeyboardHookEngine` 全部热键表与回调。
    pub fn reinstall(&mut self) -> bool {
        use windows::Win32::System::Threading::GetCurrentThreadId;

        let cur_tid = unsafe { GetCurrentThreadId() };
        let hook_tid = self.thread_id.load(Ordering::Acquire);
        if cur_tid != 0 && cur_tid == hook_tid {
            t3k_logging::t3k_warn!("KeyboardHook: 拒绝在独立输入线程内部自重装");
            return false;
        }
        let tracker = Arc::clone(self.keyboard.health_tracker());
        if tracker
            .reinstalling
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return self.is_keyboard_hook_installed();
        }

        self.stop_inner();
        let res = Self::spawn_hook_thread(
            Arc::clone(&self.keyboard),
            Arc::clone(&self.mouse),
            self.probe_event_raw,
            Arc::clone(&self.probe_ack_seq),
        );
        tracker.reinstalling.store(false, Ordering::Release);

        match res {
            Ok((tid, jh, ptr)) => {
                self.thread_id = tid;
                self.join_handle = Some(jh);
                self.retired_target = ptr;
                let ok = self.is_keyboard_hook_installed();
                if ok {
                    tracker.reinstall_count.fetch_add(1, Ordering::AcqRel);
                    t3k_logging::t3k_info!(
                        "KeyboardHook: WH_KEYBOARD_LL/WH_MOUSE_LL 已无损重装（保留全部回调与热键表）"
                    );
                }
                ok
            }
            Err(err) => {
                t3k_logging::t3k_error!("KeyboardHook: 无损重装失败: {err}");
                false
            }
        }
    }

    /// `WM_HOTKEY` 外部触发健康检查：若距离上次钩子事件/安装超过阈值且通过 5s 冷却，执行无损重装。
    pub fn ensure_healthy_on_external_trigger(&mut self, stale_threshold_ms: u64) -> bool {
        use windows::Win32::System::SystemInformation::GetTickCount64;

        let now_ms = unsafe { GetTickCount64() };
        let installed = self.is_keyboard_hook_installed();
        let tracker = Arc::clone(self.keyboard.health_tracker());
        let last_ev = tracker.last_event_tick_ms.load(Ordering::Acquire);
        let last_inst = tracker.last_install_tick_ms.load(Ordering::Acquire);
        let status = crate::keyboard_hook::evaluate_external_trigger_health(
            installed,
            now_ms,
            last_ev,
            last_inst,
            stale_threshold_ms,
        );
        if status == crate::keyboard_hook::HookHealthStatus::NotInstalled {
            return false;
        }
        if status == crate::keyboard_hook::HookHealthStatus::Healthy {
            return true;
        }
        if !tracker.try_acquire_auto_reinstall_cooldown(now_ms) {
            return false;
        }
        t3k_logging::t3k_warn!(
            "KeyboardHook: WM_HOTKEY 检测到钩子疑似静默失活 (status={status:?}), 执行 5s 冷却无损重装"
        );
        self.reinstall()
    }

    /// 焦点恢复 / 离场健康探针 (`WM_APP+0x37`)：验证钩子句柄、线程存活与消息泵应答。
    pub fn ensure_healthy_on_focus_restore(&mut self) -> bool {
        use windows::Win32::Foundation::{HANDLE, LPARAM, WAIT_OBJECT_0, WPARAM};
        use windows::Win32::System::SystemInformation::GetTickCount64;
        use windows::Win32::System::Threading::{
            GetCurrentThreadId, ResetEvent, WaitForSingleObject,
        };
        use windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW;

        let tracker = Arc::clone(self.keyboard.health_tracker());
        let desired = tracker.desired_installed.load(Ordering::Acquire);
        let has_hook_handle = self.is_keyboard_hook_installed();
        if !desired && !has_hook_handle {
            return false;
        }
        if tracker.reinstalling.load(Ordering::Acquire) {
            return has_hook_handle;
        }
        let tid = self.thread_id.load(Ordering::Acquire);
        let cur_tid = unsafe { GetCurrentThreadId() };
        if cur_tid != 0 && cur_tid == tid {
            return true;
        }
        let thread_alive = tid != 0 && self.join_handle.as_ref().is_some_and(|j| !j.is_finished());

        let mut probe_responded = false;
        let mut callback_or_recent = DEDICATED_HOOK_ACTIVE_CALLS.load(Ordering::Acquire) > 0;
        let probe_start_ms = unsafe { GetTickCount64() };
        if has_hook_handle && tid != 0 && thread_alive && !callback_or_recent {
            if self.probe_event_raw != 0 {
                let seq = self.probe_seq.fetch_add(1, Ordering::AcqRel) + 1;
                let ev_handle = HANDLE(self.probe_event_raw as *mut std::ffi::c_void);
                unsafe {
                    let _ = ResetEvent(ev_handle);
                    if PostThreadMessageW(
                        tid,
                        crate::constants::WM_KEYBOARD_HOOK_HEALTH_PROBE,
                        WPARAM(seq as usize),
                        LPARAM(0),
                    )
                    .is_ok()
                    {
                        if WaitForSingleObject(
                            ev_handle,
                            crate::constants::FOCUS_RESTORE_HEALTH_PROBE_TIMEOUT_MS,
                        ) == WAIT_OBJECT_0
                        {
                            probe_responded = self.probe_ack_seq.load(Ordering::Acquire) >= seq;
                        } else {
                            callback_or_recent =
                                DEDICATED_HOOK_ACTIVE_CALLS.load(Ordering::Acquire) > 0
                                    || tracker.last_event_tick_ms.load(Ordering::Acquire)
                                        >= probe_start_ms
                                    || self.probe_ack_seq.load(Ordering::Acquire) >= seq;
                        }
                    }
                }
            } else {
                probe_responded = true;
            }
        }

        let status = crate::keyboard_hook::evaluate_focus_restore_health(
            desired,
            has_hook_handle,
            tid != 0,
            thread_alive,
            probe_responded,
            callback_or_recent,
        );
        if status == crate::keyboard_hook::HookHealthStatus::Healthy {
            return true;
        }
        if status == crate::keyboard_hook::HookHealthStatus::NotInstalled {
            return false;
        }
        let now_ms = unsafe { GetTickCount64() };
        if !tracker.try_acquire_auto_reinstall_cooldown(now_ms) {
            return false;
        }
        t3k_logging::t3k_warn!(
            "KeyboardHook: 焦点恢复健康探针异常 (status={status:?}), 执行无损重装"
        );
        self.reinstall()
    }

    /// OS 关机快车道：零锁、零 join 阻塞，瞬间原子停发、脱钩并投递 `WM_QUIT`。
    pub fn fast_detach_for_os_shutdown(&self) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            HHOOK, PostThreadMessageW, UnhookWindowsHookEx, WM_QUIT,
        };

        DEDICATED_HOOK_DISPATCH_ENABLED.store(false, Ordering::Release);
        let kb = DEDICATED_KB_HHOOK_RAW.swap(0, Ordering::AcqRel);
        if kb != 0 {
            unsafe {
                let _ = UnhookWindowsHookEx(HHOOK(kb as *mut std::ffi::c_void));
            }
        }
        let ms = DEDICATED_MOUSE_HHOOK_RAW.swap(0, Ordering::AcqRel);
        if ms != 0 {
            unsafe {
                let _ = UnhookWindowsHookEx(HHOOK(ms as *mut std::ffi::c_void));
            }
        }
        let tid = self.thread_id.swap(0, Ordering::AcqRel);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// 正常优雅停止并回收目标指针（杜绝钩子线程 UAF）。
    pub fn stop(mut self) {
        self.stop_inner();
    }

    fn stop_inner(&mut self) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            HHOOK, PostThreadMessageW, UnhookWindowsHookEx, WM_QUIT,
        };

        DEDICATED_HOOK_DISPATCH_ENABLED.store(false, Ordering::Release);
        let kb = DEDICATED_KB_HHOOK_RAW.swap(0, Ordering::AcqRel);
        if kb != 0 {
            unsafe {
                let _ = UnhookWindowsHookEx(HHOOK(kb as *mut std::ffi::c_void));
            }
        }
        let ms = DEDICATED_MOUSE_HHOOK_RAW.swap(0, Ordering::AcqRel);
        if ms != 0 {
            unsafe {
                let _ = UnhookWindowsHookEx(HHOOK(ms as *mut std::ffi::c_void));
            }
        }
        let tid = self.thread_id.swap(0, Ordering::AcqRel);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(jh) = self.join_handle.take() {
            let _ = jh.join();
        }
        if !self.retired_target.is_null() {
            let _ = DEDICATED_HOOK_TARGET_PTR.compare_exchange(
                self.retired_target,
                std::ptr::null_mut(),
                Ordering::SeqCst,
                Ordering::Relaxed,
            );
            for _ in 0..100 {
                if DEDICATED_HOOK_ACTIVE_CALLS.load(Ordering::SeqCst) == 0 {
                    break;
                }
                std::hint::spin_loop();
            }
            if DEDICATED_HOOK_ACTIVE_CALLS.load(Ordering::SeqCst) == 0 {
                unsafe {
                    drop(Box::from_raw(self.retired_target));
                }
                self.retired_target = std::ptr::null_mut();
            }
        }
    }
}

impl Drop for DedicatedInputHookThread {
    fn drop(&mut self) {
        self.stop_inner();
        if self.probe_event_raw != 0 {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(
                    windows::Win32::Foundation::HANDLE(
                        self.probe_event_raw as *mut std::ffi::c_void,
                    ),
                );
            }
            self.probe_event_raw = 0;
        }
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

    #[test]
    fn mouse_stream_filters_internal_and_remapper_tags_and_distinguishes_horizontal_wheel() {
        // 内部回放右键 / 映射输出 / 滚屏滚动 均绝不可污染 SHM 鼠标流
        assert_eq!(classify_mouse_stream_event(WM_RBUTTONDOWN, TAG_INTERNAL_MOUSE), None);
        assert_eq!(classify_mouse_stream_event(WM_RBUTTONUP, TAG_INTERNAL_MOUSE), None);
        assert_eq!(classify_mouse_stream_event(WM_LBUTTONDOWN, TAG_REMAPPER_OUTPUT), None);
        assert_eq!(classify_mouse_stream_event(WM_MOUSEWHEEL, TAG_SCROLL_CAPTURE_WHEEL), None);

        // 正常物理事件保留精确编码，且纵向滚轮=0 / 横向滚轮=1 严格区分
        assert_eq!(classify_mouse_stream_event(WM_LBUTTONDOWN, 0), Some((2, 1)));
        assert_eq!(classify_mouse_stream_event(WM_RBUTTONDOWN, 0), Some((2, 2)));
        assert_eq!(classify_mouse_stream_event(WM_MBUTTONDOWN, 0), Some((2, 3)));
        assert_eq!(classify_mouse_stream_event(WM_MOUSEWHEEL, 0), Some((4, 0)));
        assert_eq!(classify_mouse_stream_event(WM_MOUSEHWHEEL, 0), Some((4, 1)));
    }

    #[test]
    fn low_level_mouse_timestamp_uses_kernel_time_and_falls_back_when_zero() {
        assert_eq!(resolve_low_level_mouse_timestamp_ms(123_456, 999_999), 123_456);
        assert_eq!(resolve_low_level_mouse_timestamp_ms(0, 777_888), 777_888);
        // 验证连续内核时间戳单调递增不会被 GetMessageTime 冻结
        let t1 = resolve_low_level_mouse_timestamp_ms(10_000, 10_000);
        let t2 = resolve_low_level_mouse_timestamp_ms(10_008, 10_008);
        assert_eq!(t2.wrapping_sub(t1), 8);
    }

    #[test]
    fn registry_vm_probe_is_cached_once_across_repeated_hot_path_calls() {
        let e1 = MouseHookEngine::new(None);
        let e2 = MouseHookEngine::new(None);
        let first = e1.is_virtual_or_remote_environment();
        for _ in 0..50 {
            assert_eq!(e1.is_virtual_or_remote_environment(), first);
            assert_eq!(e2.is_virtual_or_remote_environment(), first);
        }
        assert!(BIOS_REGISTRY_PROBE_CALLS.load(Ordering::Relaxed) <= 1);
    }
}
