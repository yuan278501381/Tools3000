//! 无锁输入仲裁总线 (`InputArbitrator`)：64-bit `InputContextBits` + 无锁 RCU 10+10 固定优先级槽位表 + `FixedVkTtlTable`。
//!
//! 设计铁律（对齐 `1eb79530` 第 4 刀与 Rule-R1/R8）：
//! 1. 热路径 `1ns` 位运算判定 `(ctx & slot.bypass_mask) != 0` 静默，0 互斥锁、0 堆分配、0 `trimWorkingSet`；
//! 2. `InputContextBits` Bit 0..=16（含 Bit 13 `SENSITIVE_PASSWORD_FIELD` 与 Bit 14..16 `QuickSwitch`/`UiRecordingHotkey`）；
//! 3. 无锁 RCU 10 键盘槽 (0..=9) + 10 鼠标槽 (0..=9) 固定优先级裁决；
//! 4. `FixedVkTtlTable` 采用单 `AtomicU64` 打包 `(valid | vk | timestamp_ms)` 实现 0 锁 0 分配去重；
//! 5. 单向镜像写入 `SharedInputCoherenceBlock` 共享内存与零分配跨进程流槽 (`InputStreamSink`)。

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::hint::spin_loop;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::coherence::SharedInputCoherence;
use crate::keyboard_hook::KeyboardHookEvent;
use crate::mouse_hook::MouseHookEvent;

/// 64-bit 原子输入上下文位图常量 (`InputContextBits`, Bit 0..=16)。
pub mod input_context_bits {
    pub const PAUSED: u64 = 1 << 0;
    pub const FULLSCREEN: u64 = 1 << 1;
    pub const REMOTE_SESSION: u64 = 1 << 2;
    pub const EXCLUDED_APP: u64 = 1 << 3;
    pub const CAPTURE_FREEZE: u64 = 1 << 4;
    pub const CAPTURE_OVERLAY: u64 = 1 << 5;
    pub const SCROLL_OVERLAY: u64 = 1 << 6;
    pub const TEXT_EDIT: u64 = 1 << 7;
    pub const ANNOTATOR: u64 = 1 << 8;
    pub const RECORDING: u64 = 1 << 9;
    pub const WINDOW_PICKER_MODAL: u64 = 1 << 10;
    pub const SESSION_LOCKED: u64 = 1 << 11;
    pub const POWER_SUSPENDED: u64 = 1 << 12;
    /// R3.4 敏感密码窗 1ns 脱钩避让位（KeePass / Bitwarden / 1Password / 安全桌面 / UIA `IsPassword`）。
    pub const SENSITIVE_PASSWORD_FIELD: u64 = 1 << 13;
    pub const QUICK_SWITCH_ACTIVE: u64 = 1 << 14;
    pub const QUICK_SWITCH_SEARCH_LOCKED: u64 = 1 << 15;
    /// GPUI 录制快捷键静默位。
    pub const UI_RECORDING_HOTKEY: u64 = 1 << 16;

    /// 全局键盘拦截无条件静默掩码（含密码框避让、暂停、远控、锁屏、休眠、UI 录键）。
    pub const DEFAULT_KEYBOARD_BYPASS_MASK: u64 = PAUSED
        | REMOTE_SESSION
        | SESSION_LOCKED
        | POWER_SUSPENDED
        | SENSITIVE_PASSWORD_FIELD
        | UI_RECORDING_HOTKEY;

    /// 全局鼠标拦截默认静默掩码（含密码框避让、暂停、全屏、锁屏、休眠、UI 录键）。
    pub const DEFAULT_MOUSE_BYPASS_MASK: u64 = PAUSED
        | FULLSCREEN
        | SESSION_LOCKED
        | POWER_SUSPENDED
        | SENSITIVE_PASSWORD_FIELD
        | UI_RECORDING_HOTKEY;
}

/// 键盘 10 槽固定优先级索引 (`0..=9`)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum KeyboardSlotKind {
    ScrollCaptureNav = 0,
    Activity = 1,
    OverlayNav = 2,
    LowLevel = 3,
    ContextPriority = 4,
    QuickLook = 5,
    DialogType = 6,
    ExplorerType = 7,
    TripleSpace = 8,
    TextExpander = 9,
}

impl KeyboardSlotKind {
    pub const COUNT: usize = 10;

    pub const ALL: [Self; Self::COUNT] = [
        Self::ScrollCaptureNav,
        Self::Activity,
        Self::OverlayNav,
        Self::LowLevel,
        Self::ContextPriority,
        Self::QuickLook,
        Self::DialogType,
        Self::ExplorerType,
        Self::TripleSpace,
        Self::TextExpander,
    ];
}

/// 鼠标 10 槽固定优先级索引 (`0..=9`)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum MouseSlotKind {
    ScrollWheel = 0,
    SelectionTranslate = 1,
    OverlayWheel = 2,
    HotZone = 3,
    RegionDrag = 4,
    MouseRemap = 5,
    PreIntercept = 6,
    Gesture = 7,
    RawMove = 8,
    MouseActivity = 9,
}

impl MouseSlotKind {
    pub const COUNT: usize = 10;

    pub const ALL: [Self; Self::COUNT] = [
        Self::ScrollWheel,
        Self::SelectionTranslate,
        Self::OverlayWheel,
        Self::HotZone,
        Self::RegionDrag,
        Self::MouseRemap,
        Self::PreIntercept,
        Self::Gesture,
        Self::RawMove,
        Self::MouseActivity,
    ];
}

/// 单 `AtomicU64` 打包 `(valid | vk | timestamp_ms)` 的零锁零分配固定 TTL 去重表。
///
/// 位布局 (`u64`):
/// - bit 63: `valid` 标志 (`1` 表示有效条目)
/// - bit 48..62 (15 bits): `vk` (`0..=0x7FFF`)
/// - bit 0..47 (48 bits): `timestamp_ms`（足够连续运行 8,900+ 年不回绕）
pub struct FixedVkTtlTable {
    entries: [AtomicU64; 256],
}

impl Default for FixedVkTtlTable {
    fn default() -> Self {
        Self::new()
    }
}

impl FixedVkTtlTable {
    const VALID_BIT: u64 = 1u64 << 63;
    const VK_SHIFT: u32 = 48;
    const VK_MASK: u64 = 0x7FFF;
    const TS_MASK: u64 = (1u64 << 48) - 1;

    pub const fn new() -> Self {
        Self {
            entries: [const { AtomicU64::new(0) }; 256],
        }
    }

    #[inline]
    pub const fn pack(vk: u32, timestamp_ms: u64) -> u64 {
        Self::VALID_BIT
            | (((vk as u64) & Self::VK_MASK) << Self::VK_SHIFT)
            | (timestamp_ms & Self::TS_MASK)
    }

    #[inline]
    pub const fn unpack(packed: u64) -> Option<(u32, u64)> {
        if (packed & Self::VALID_BIT) == 0 {
            return None;
        }
        let vk = ((packed >> Self::VK_SHIFT) & Self::VK_MASK) as u32;
        let ts = packed & Self::TS_MASK;
        Some((vk, ts))
    }

    /// 记录键码消费时间戳（单条 `AtomicU64::store`，0 锁 0 分配）。
    #[inline]
    pub fn mark(&self, vk: u32, now_ms: u64) {
        let idx = (vk as usize) & 0xFF;
        self.entries[idx].store(Self::pack(vk, now_ms), Ordering::Release);
    }

    /// 判定 `vk` 在当前 `now_ms` 是否仍处于 `ttl_ms` 有效期内（单条 `AtomicU64::load`）。
    #[inline]
    pub fn is_alive(&self, vk: u32, now_ms: u64, ttl_ms: u64) -> bool {
        let idx = (vk as usize) & 0xFF;
        let packed = self.entries[idx].load(Ordering::Acquire);
        let Some((stored_vk, stored_ts)) = Self::unpack(packed) else {
            return false;
        };
        if stored_vk != (vk & 0x7FFF) || stored_ts == 0 {
            return false;
        }
        let now_masked = now_ms & Self::TS_MASK;
        now_masked >= stored_ts && (now_masked - stored_ts) <= ttl_ms
    }

    /// 原子消费并返回该 `vk` 先前是否在 `ttl_ms` 内有效（命中并立即清除）。
    #[inline]
    pub fn take_if_alive(&self, vk: u32, now_ms: u64, ttl_ms: u64) -> bool {
        let idx = (vk as usize) & 0xFF;
        let cur = self.entries[idx].load(Ordering::Acquire);
        let Some((stored_vk, stored_ts)) = Self::unpack(cur) else {
            return false;
        };
        let now_masked = now_ms & Self::TS_MASK;
        if stored_vk != (vk & 0x7FFF)
            || stored_ts == 0
            || now_masked < stored_ts
            || (now_masked - stored_ts) > ttl_ms
        {
            return false;
        }
        self.entries[idx]
            .compare_exchange(cur, 0, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    }

    #[inline]
    pub fn clear(&self, vk: u32) {
        let idx = (vk as usize) & 0xFF;
        self.entries[idx].store(0, Ordering::Release);
    }

    pub fn clear_all(&self) {
        for slot in &self.entries {
            slot.store(0, Ordering::Release);
        }
    }
}

/// 键盘仲裁槽回调签名（返回 `true` 表示事件已消费拦截）。
pub type KeyboardSlotHandler = Arc<dyn Fn(&KeyboardHookEvent) -> bool + Send + Sync + 'static>;
/// 鼠标仲裁槽回调签名（返回 `true` 表示事件已消费拦截）。
pub type MouseSlotHandler = Arc<dyn Fn(&MouseHookEvent) -> bool + Send + Sync + 'static>;

/// 零堆分配跨进程输入流写入函数指针（由 `t3k-app` 桥接至 `t3k_ipc::shm_ring::InputStreamRingView`）。
pub type RawInputStreamSinkFn = unsafe fn(
    ctx: *const c_void,
    event_kind: u32,
    vk_or_button: u32,
    x: i32,
    y: i32,
    delta: i32,
    timestamp_ms: u32,
);

/// RCU 槽位条目。
#[derive(Clone)]
struct KeyboardSlotEntry {
    bypass_mask: u64,
    handler: KeyboardSlotHandler,
}

#[derive(Clone)]
struct MouseSlotEntry {
    bypass_mask: u64,
    handler: MouseSlotHandler,
}

#[derive(Clone)]
struct ArbitratorSnapshot {
    keyboard_slots: [Option<KeyboardSlotEntry>; KeyboardSlotKind::COUNT],
    mouse_slots: [Option<MouseSlotEntry>; MouseSlotKind::COUNT],
}

impl Default for ArbitratorSnapshot {
    fn default() -> Self {
        Self {
            keyboard_slots: std::array::from_fn(|_| None),
            mouse_slots: std::array::from_fn(|_| None),
        }
    }
}

/// 键盘槽仲裁结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardSlotDispatchResult {
    /// 未命中任何槽位，透传后续管线。
    PassThrough,
    /// 被指定优先级槽位消费拦截。
    ConsumedBy(KeyboardSlotKind),
}

/// 鼠标槽仲裁结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseSlotDispatchResult {
    /// 未命中任何槽位，透传。
    PassThrough,
    /// 被指定优先级槽位消费拦截。
    ConsumedBy(MouseSlotKind),
}

struct RcuEpochSlot {
    readers: AtomicUsize,
    ptr: *mut ArbitratorSnapshot,
}

/// 两代无锁 RCU 快照管理器：
/// - 读路径 0 互斥锁、0 堆分配、仅 1 次 `fetch_add` / `fetch_sub`；
/// - 写路径先发布新快照并延迟回收无读者旧快照，可安全应对回调内重入更新。
struct RcuSnapshotStorage {
    current: AtomicPtr<ArbitratorSnapshot>,
    active_epoch: AtomicUsize,
    epoch_readers: [AtomicUsize; 2],
    write_guard: Mutex<RetiredSnapshots>,
}

struct RetiredSnapshots {
    pending: Vec<RcuEpochSlot>,
}

// SAFETY: `ArbitratorSnapshot` 内全部条目均为 `Send + Sync`，且读写经原子 Epoch 严格保护内存生命周期。
unsafe impl Send for RcuSnapshotStorage {}
unsafe impl Sync for RcuSnapshotStorage {}

impl RcuSnapshotStorage {
    fn new(initial: ArbitratorSnapshot) -> Self {
        let ptr = Box::into_raw(Box::new(initial));
        Self {
            current: AtomicPtr::new(ptr),
            active_epoch: AtomicUsize::new(0),
            epoch_readers: [AtomicUsize::new(0), AtomicUsize::new(0)],
            write_guard: Mutex::new(RetiredSnapshots {
                pending: Vec::new(),
            }),
        }
    }

    #[inline]
    fn read_guard(&self) -> RcuReadGuard<'_> {
        let epoch = self.active_epoch.load(Ordering::Acquire) & 1;
        self.epoch_readers[epoch].fetch_add(1, Ordering::AcqRel);
        let ptr = self.current.load(Ordering::Acquire);
        RcuReadGuard {
            storage: self,
            epoch,
            ptr,
        }
    }

    fn update_with<F>(&self, mutator: F)
    where
        F: FnOnce(&mut ArbitratorSnapshot),
    {
        let mut retired = match self.write_guard.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };

        // 先回收已无活跃读者的历史快照
        Self::reclaim_quiescent(&self.epoch_readers, &mut retired.pending);

        let old_ptr = self.current.load(Ordering::Acquire);
        let mut next_snap = unsafe { (&*old_ptr).clone() };
        mutator(&mut next_snap);
        let new_ptr = Box::into_raw(Box::new(next_snap));

        let old_epoch = self.active_epoch.load(Ordering::Acquire) & 1;
        self.current.store(new_ptr, Ordering::Release);
        self.active_epoch.store(old_epoch ^ 1, Ordering::Release);

        // 短暂自旋等待旧 Epoch 读者退出（若存在回调重入则延后至下次更新或 Drop 回收，绝不死锁）
        for _ in 0..64 {
            if self.epoch_readers[old_epoch].load(Ordering::Acquire) == 0 {
                unsafe {
                    drop(Box::from_raw(old_ptr));
                }
                return;
            }
            spin_loop();
        }
        retired.pending.push(RcuEpochSlot {
            readers: AtomicUsize::new(old_epoch),
            ptr: old_ptr,
        });
    }

    fn reclaim_quiescent(epoch_readers: &[AtomicUsize; 2], pending: &mut Vec<RcuEpochSlot>) {
        pending.retain(|slot| {
            let ep = slot.readers.load(Ordering::Relaxed) & 1;
            if epoch_readers[ep].load(Ordering::Acquire) == 0 {
                unsafe {
                    drop(Box::from_raw(slot.ptr));
                }
                false
            } else {
                true
            }
        });
    }
}

impl Drop for RcuSnapshotStorage {
    fn drop(&mut self) {
        let cur = self.current.swap(null_mut(), Ordering::AcqRel);
        if !cur.is_null() {
            unsafe {
                drop(Box::from_raw(cur));
            }
        }
        if let Ok(mut retired) = self.write_guard.lock() {
            for slot in retired.pending.drain(..) {
                if !slot.ptr.is_null() {
                    unsafe {
                        drop(Box::from_raw(slot.ptr));
                    }
                }
            }
        }
    }
}

struct RcuReadGuard<'a> {
    storage: &'a RcuSnapshotStorage,
    epoch: usize,
    ptr: *const ArbitratorSnapshot,
}

impl<'a> RcuReadGuard<'a> {
    #[inline]
    fn snapshot(&self) -> &ArbitratorSnapshot {
        // SAFETY: 持有 `epoch_readers[epoch]` 计数 > 0，写路径确保该代归零前绝不释放 `ptr`。
        unsafe { &*self.ptr }
    }
}

impl Drop for RcuReadGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        self.storage.epoch_readers[self.epoch].fetch_sub(1, Ordering::Release);
    }
}

/// 跨进程 POD 输入流零分配转发句柄（原子读指针，热路径 0 锁 0 堆分配）。
struct StreamSinkSlot {
    active: AtomicBool,
    ctx: AtomicPtr<c_void>,
    func: UnsafeCell<Option<RawInputStreamSinkFn>>,
    update_lock: Mutex<()>,
}

unsafe impl Send for StreamSinkSlot {}
unsafe impl Sync for StreamSinkSlot {}

impl StreamSinkSlot {
    const fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            ctx: AtomicPtr::new(null_mut()),
            func: UnsafeCell::new(None),
            update_lock: Mutex::new(()),
        }
    }

    fn install(&self, ctx: *const c_void, func: RawInputStreamSinkFn) {
        let _g = self.update_lock.lock().unwrap_or_else(|p| p.into_inner());
        self.active.store(false, Ordering::Release);
        self.ctx.store(ctx.cast_mut(), Ordering::Release);
        unsafe {
            *self.func.get() = Some(func);
        }
        self.active.store(true, Ordering::Release);
    }

    fn clear(&self) {
        let _g = self.update_lock.lock().unwrap_or_else(|p| p.into_inner());
        self.active.store(false, Ordering::Release);
        self.ctx.store(null_mut(), Ordering::Release);
        unsafe {
            *self.func.get() = None;
        }
    }

    #[inline]
    fn emit(
        &self,
        event_kind: u32,
        vk_or_button: u32,
        x: i32,
        y: i32,
        delta: i32,
        timestamp_ms: u32,
    ) {
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        let ctx = self.ctx.load(Ordering::Acquire);
        if ctx.is_null() {
            return;
        }
        let func_opt = unsafe { *self.func.get() };
        if let Some(f) = func_opt {
            unsafe { f(ctx, event_kind, vk_or_button, x, y, delta, timestamp_ms) };
        }
    }
}

/// 统一输入仲裁总线 (`InputArbitrator`)。
pub struct InputArbitrator {
    context_bits: AtomicU64,
    snapshots: RcuSnapshotStorage,
    context_vk_ttl: FixedVkTtlTable,
    text_expander_vk_ttl: FixedVkTtlTable,
    coherence: Mutex<Option<Arc<SharedInputCoherence>>>,
    stream_sink: StreamSinkSlot,
}

impl Default for InputArbitrator {
    fn default() -> Self {
        Self::new(None)
    }
}

impl InputArbitrator {
    pub fn new(coherence: Option<Arc<SharedInputCoherence>>) -> Self {
        Self {
            context_bits: AtomicU64::new(0),
            snapshots: RcuSnapshotStorage::new(ArbitratorSnapshot::default()),
            context_vk_ttl: FixedVkTtlTable::new(),
            text_expander_vk_ttl: FixedVkTtlTable::new(),
            coherence: Mutex::new(coherence),
            stream_sink: StreamSinkSlot::new(),
        }
    }

    /// 绑定或替换 `SharedInputCoherence`（立即同步当前 64-bit `InputContextBits`）。
    pub fn attach_coherence(&self, coherence: Option<Arc<SharedInputCoherence>>) {
        let bits = self.context_bits.load(Ordering::Acquire);
        if let Some(ref coh) = coherence {
            Self::sync_coherence_bits(coh, bits);
        }
        let mut slot = self.coherence.lock().unwrap_or_else(|p| p.into_inner());
        *slot = coherence;
    }

    /// 安装零分配输入流写入汇（例如 `t3k_ipc::shm_ring::InputStreamRingView`）。
    ///
    /// # Safety
    /// 调用方须保证在 `clear_stream_sink()` 被调用前 `ctx` 持续有效且线程安全。
    pub unsafe fn set_raw_stream_sink(&self, ctx: *const c_void, func: RawInputStreamSinkFn) {
        self.stream_sink.install(ctx, func);
    }

    /// 卸载输入流写入汇。
    pub fn clear_stream_sink(&self) {
        self.stream_sink.clear();
    }

    /// 热路径：单条指令写入流事件（0 锁 0 堆分配）。
    #[inline]
    pub fn emit_stream_event(
        &self,
        event_kind: u32,
        vk_or_button: u32,
        x: i32,
        y: i32,
        delta: i32,
        timestamp_ms: u32,
    ) {
        self.stream_sink
            .emit(event_kind, vk_or_button, x, y, delta, timestamp_ms);
    }

    /// 1ns 原子读取当前 64-bit `InputContextBits`。
    #[inline]
    pub fn context_bits(&self) -> u64 {
        self.context_bits.load(Ordering::Acquire)
    }

    /// 1ns 原子检查是否命中任意屏蔽位：`(ctx & mask) != 0`。
    #[inline]
    pub fn is_silenced(&self, bypass_mask: u64) -> bool {
        (self.context_bits.load(Ordering::Acquire) & bypass_mask) != 0
    }

    /// 检查 Bit 13 `SENSITIVE_PASSWORD_FIELD` 是否置位。
    #[inline]
    pub fn is_sensitive_password_field(&self) -> bool {
        self.is_silenced(input_context_bits::SENSITIVE_PASSWORD_FIELD)
    }

    /// 原子置位/清除单个或多个上下文位，并单向镜像至 `SharedInputCoherenceBlock`。
    pub fn set_context_bit(&self, bit_mask: u64, enabled: bool) -> u64 {
        let next = if enabled {
            self.context_bits.fetch_or(bit_mask, Ordering::AcqRel) | bit_mask
        } else {
            self.context_bits.fetch_and(!bit_mask, Ordering::AcqRel) & !bit_mask
        };
        if let Ok(guard) = self.coherence.lock()
            && let Some(ref coh) = *guard
        {
            Self::sync_coherence_bits(coh, next);
        }
        next
    }

    /// 原子更新上下文位掩码 `(clear_mask, set_mask)`，并同步至 `SharedInputCoherenceBlock`。
    pub fn update_context_bits(&self, clear_mask: u64, set_mask: u64) -> u64 {
        let mut cur = self.context_bits.load(Ordering::Acquire);
        let next = loop {
            let candidate = (cur & !clear_mask) | set_mask;
            match self.context_bits.compare_exchange_weak(
                cur,
                candidate,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break candidate,
                Err(actual) => cur = actual,
            }
        };
        if let Ok(guard) = self.coherence.lock()
            && let Some(ref coh) = *guard
        {
            Self::sync_coherence_bits(coh, next);
        }
        next
    }

    /// 从共享内存拉取客户端写入的 QuickSwitch 标志位（Bit 14..=15）与宿主本地位合并。
    pub fn pull_coherence_client_bits(&self) -> u64 {
        let (active, locked) = if let Ok(guard) = self.coherence.lock()
            && let Some(ref coh) = *guard
        {
            (
                coh.is_quick_switch_active(),
                coh.is_quick_switch_search_locked(),
            )
        } else {
            (false, false)
        };
        let mut set_mask = 0u64;
        if active {
            set_mask |= input_context_bits::QUICK_SWITCH_ACTIVE;
        }
        if locked {
            set_mask |= input_context_bits::QUICK_SWITCH_SEARCH_LOCKED;
        }
        self.update_context_bits(
            input_context_bits::QUICK_SWITCH_ACTIVE
                | input_context_bits::QUICK_SWITCH_SEARCH_LOCKED,
            set_mask,
        )
    }

    fn sync_coherence_bits(coh: &SharedInputCoherence, bits: u64) {
        coh.write_host_context_bits(bits);
        let capture_active = (bits
            & (input_context_bits::CAPTURE_FREEZE | input_context_bits::CAPTURE_OVERLAY))
            != 0;
        coh.set_capture_active(capture_active);
    }

    /// 通知 `SharedInputCoherence` 刚刚消费了一次 Alt 组合操作（如 Alt+Tab / Alt+拖拽 / Alt+滚轮），
    /// 立即熔断双击 Alt 候选态，杜绝误触 Spotlight 等双击 Alt 热键（无阻塞 `try_lock`）。
    pub fn notify_alt_combo_consumed(&self) {
        if let Ok(guard) = self.coherence.try_lock()
            && let Some(ref coh) = *guard
        {
            coh.notify_alt_combo_consumed();
        }
    }

    /// 注册/替换键盘固定优先级槽位（RCU 无锁发布）。
    pub fn set_keyboard_slot(
        &self,
        slot: KeyboardSlotKind,
        bypass_mask: u64,
        handler: Option<KeyboardSlotHandler>,
    ) {
        self.snapshots.update_with(|snap| {
            snap.keyboard_slots[slot as usize] = handler.map(|h| KeyboardSlotEntry {
                bypass_mask,
                handler: h,
            });
        });
    }

    /// 注册/替换鼠标固定优先级槽位（RCU 无锁发布）。
    pub fn set_mouse_slot(
        &self,
        slot: MouseSlotKind,
        bypass_mask: u64,
        handler: Option<MouseSlotHandler>,
    ) {
        self.snapshots.update_with(|snap| {
            snap.mouse_slots[slot as usize] = handler.map(|h| MouseSlotEntry {
                bypass_mask,
                handler: h,
            });
        });
    }

    /// 键盘 10 槽热路径无锁分发（严格按 0..=9 固定优先级，每槽 `1ns` `(ctx & bypass_mask) != 0` 静默）。
    #[inline]
    pub fn dispatch_keyboard_slots(&self, event: &KeyboardHookEvent) -> KeyboardSlotDispatchResult {
        let ctx = self.context_bits.load(Ordering::Acquire);
        let guard = self.snapshots.read_guard();
        let snap = guard.snapshot();
        for kind in KeyboardSlotKind::ALL {
            if let Some(ref entry) = snap.keyboard_slots[kind as usize]
                && (ctx & entry.bypass_mask) == 0
                && (entry.handler)(event)
            {
                return KeyboardSlotDispatchResult::ConsumedBy(kind);
            }
        }
        KeyboardSlotDispatchResult::PassThrough
    }

    /// 鼠标 10 槽热路径无锁分发（严格按 0..=9 固定优先级，每槽 `1ns` `(ctx & bypass_mask) != 0` 静默）。
    #[inline]
    pub fn dispatch_mouse_slots(&self, event: &MouseHookEvent) -> MouseSlotDispatchResult {
        let ctx = self.context_bits.load(Ordering::Acquire);
        let guard = self.snapshots.read_guard();
        let snap = guard.snapshot();
        for kind in MouseSlotKind::ALL {
            if let Some(ref entry) = snap.mouse_slots[kind as usize]
                && (ctx & entry.bypass_mask) == 0
                && (entry.handler)(event)
            {
                return MouseSlotDispatchResult::ConsumedBy(kind);
            }
        }
        MouseSlotDispatchResult::PassThrough
    }

    /// 上下文键 TTL 去重表（`CONSUMED_CONTEXT_VK_TTL_MS`）。
    #[inline]
    pub fn context_vk_ttl(&self) -> &FixedVkTtlTable {
        &self.context_vk_ttl
    }

    /// 文本扩展器键 TTL 去重表（`CONSUMED_TEXT_EXPANDER_VK_TTL_MS`）。
    #[inline]
    pub fn text_expander_vk_ttl(&self) -> &FixedVkTtlTable {
        &self.text_expander_vk_ttl
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use crate::coherence::SharedInputCoherenceBlock;

    #[test]
    fn fixed_vk_ttl_table_packs_vk_and_timestamp_lock_free() {
        let tbl = FixedVkTtlTable::new();
        assert!(!tbl.is_alive(0x70, 1000, 1500));

        tbl.mark(0x70, 1000);
        assert!(tbl.is_alive(0x70, 1000, 1500));
        assert!(tbl.is_alive(0x70, 2500, 1500));
        assert!(!tbl.is_alive(0x70, 2501, 1500));

        // take_if_alive 精确匹配且消费后清零
        assert!(!tbl.take_if_alive(0x70, 2501, 1500));
        tbl.mark(0x72, 3000);
        assert!(tbl.take_if_alive(0x72, 3500, 1500));
        assert!(!tbl.is_alive(0x72, 3600, 1500));
    }

    #[test]
    fn rcu_slots_priority_order_and_1ns_bypass_mask_silence() {
        let coh = Arc::new(SharedInputCoherence::new());
        let mut block = SharedInputCoherenceBlock::new_initialized();
        unsafe {
            coh.bind_external_block_for_testing(&mut block as *mut _);
        }

        let arb = InputArbitrator::new(Some(Arc::clone(&coh)));
        let trace = Arc::new(Mutex::new(Vec::<usize>::new()));

        let t_low = Arc::clone(&trace);
        arb.set_keyboard_slot(
            KeyboardSlotKind::TextExpander,
            input_context_bits::DEFAULT_KEYBOARD_BYPASS_MASK,
            Some(Arc::new(move |_| {
                t_low.lock().unwrap().push(9);
                false
            })),
        );

        let t_high = Arc::clone(&trace);
        arb.set_keyboard_slot(
            KeyboardSlotKind::ScrollCaptureNav,
            input_context_bits::SENSITIVE_PASSWORD_FIELD,
            Some(Arc::new(move |_| {
                t_high.lock().unwrap().push(0);
                true
            })),
        );

        let ev = KeyboardHookEvent {
            vk_code: b'A' as u32,
            now_tick_ms: 1000,
            ..Default::default()
        };

        // 槽 0 优先级高于槽 9，命中即消费
        assert_eq!(
            arb.dispatch_keyboard_slots(&ev),
            KeyboardSlotDispatchResult::ConsumedBy(KeyboardSlotKind::ScrollCaptureNav)
        );
        assert_eq!(*trace.lock().unwrap(), vec![0]);

        // 置位 Bit 13 SENSITIVE_PASSWORD_FIELD：两个槽瞬间 1ns 静默且同步写入 SharedInputCoherenceBlock
        arb.set_context_bit(input_context_bits::SENSITIVE_PASSWORD_FIELD, true);
        assert!(arb.is_sensitive_password_field());
        assert_eq!(
            coh.host_context_bits() & input_context_bits::SENSITIVE_PASSWORD_FIELD,
            input_context_bits::SENSITIVE_PASSWORD_FIELD
        );
        trace.lock().unwrap().clear();
        assert_eq!(
            arb.dispatch_keyboard_slots(&ev),
            KeyboardSlotDispatchResult::PassThrough
        );
        assert!(trace.lock().unwrap().is_empty());

        // 清除密码框位，并置位 CAPTURE_OVERLAY 验证 host_flags 镜像
        arb.update_context_bits(
            input_context_bits::SENSITIVE_PASSWORD_FIELD,
            input_context_bits::CAPTURE_OVERLAY,
        );
        assert!(coh.is_capture_active());

        // 验证鼠标 10 槽固定优先级 (0 < 7)
        let mouse_hits = Arc::new(AtomicUsize::new(0));
        let mh0 = Arc::clone(&mouse_hits);
        arb.set_mouse_slot(
            MouseSlotKind::ScrollWheel,
            input_context_bits::DEFAULT_MOUSE_BYPASS_MASK,
            Some(Arc::new(move |_| {
                mh0.fetch_add(1, Ordering::Relaxed);
                true
            })),
        );
        let mh7 = Arc::clone(&mouse_hits);
        arb.set_mouse_slot(
            MouseSlotKind::Gesture,
            input_context_bits::DEFAULT_MOUSE_BYPASS_MASK,
            Some(Arc::new(move |_| {
                mh7.fetch_add(10, Ordering::Relaxed);
                true
            })),
        );
        let mev = MouseHookEvent::default();
        assert_eq!(
            arb.dispatch_mouse_slots(&mev),
            MouseSlotDispatchResult::ConsumedBy(MouseSlotKind::ScrollWheel)
        );
        assert_eq!(mouse_hits.load(Ordering::Relaxed), 1);

        unsafe {
            coh.bind_external_block_for_testing(std::ptr::null_mut());
        }
    }

    #[test]
    fn raw_stream_sink_forwards_events_lock_free() {
        let count = Arc::new(AtomicUsize::new(0));
        unsafe fn sink_fn(
            ctx: *const c_void,
            kind: u32,
            vk: u32,
            x: i32,
            y: i32,
            _delta: i32,
            _ts: u32,
        ) {
            let counter = unsafe { &*(ctx as *const AtomicUsize) };
            if kind == 1 && vk == 0 && x == 100 && y == 200 {
                counter.fetch_add(1, Ordering::Relaxed);
            }
        }

        let arb = InputArbitrator::default();
        unsafe {
            arb.set_raw_stream_sink((&*count as *const AtomicUsize).cast(), sink_fn);
        }
        arb.emit_stream_event(1, 0, 100, 200, 0, 42);
        assert_eq!(count.load(Ordering::Relaxed), 1);
        arb.clear_stream_sink();
        arb.emit_stream_event(1, 0, 100, 200, 0, 43);
        assert_eq!(count.load(Ordering::Relaxed), 1);
    }
}
