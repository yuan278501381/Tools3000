//! 跨进程 `#[repr(C, align(64))]` POD 无锁 SPSC RingBuffer 与大载荷 BGRA 帧共享内存头 (SSOT)。
//!
//! 分层铁律：**零 `t3k-hooks` 依赖**，专供 P1 (`Tools3000.exe`) <-> P3 (`Tools3000_Overlay.exe`) 之间
//! 通过只读/单向共享内存传递 1000Hz 指针/按键流、`InputContextBits` 镜像及 BGRA 贴图/截图帧，
//! 彻底防止 P3 拉入 `t3k-hooks` 钩子安装代码 (Rule-R8)。

use std::ffi::OsStr;
use std::mem::{align_of, offset_of, size_of};
use std::os::windows::ffi::OsStrExt;
use std::ptr::{NonNull, null_mut};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use t3k_isolation::{build_current_user_pipe_sddl, query_current_process_user_sid};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
    MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SYNCHRONIZATION_ACCESS_RIGHTS, SetEvent,
};
use windows::core::PCWSTR;

/// 共享输入协调块魔数 (`"T3IC"`)。
pub const IPC_COHERENCE_MAGIC: u32 = 0x5433_4943;
pub const IPC_COHERENCE_VERSION: u32 = 1;

/// 输入流环形缓冲魔数 (`"T3IS"`)。
pub const INPUT_STREAM_RING_MAGIC: u32 = 0x5433_4953;
pub const INPUT_STREAM_RING_VERSION: u32 = 1;

/// BGRA 大载荷共享内存头魔数 (`"T3FS"`)。
pub const FRAME_SHM_MAGIC: u32 = 0x5433_4653;
pub const FRAME_SHM_VERSION: u32 = 1;

/// 像素格式编码：未压缩 BGRA 8-bit。
pub const FRAME_PIXEL_FORMAT_BGRA8: u32 = 1;

/// 默认跨进程输入流环形缓冲槽位数（2 的幂 = 2048）。
pub const DEFAULT_INPUT_STREAM_CAPACITY: usize = 2048;

/// 手势轨迹高频点无锁 SPSC 环形缓冲魔数 (`"T3GT"`)。
pub const GESTURE_TRAIL_RING_MAGIC: u32 = 0x5433_4754;
pub const GESTURE_TRAIL_RING_VERSION: u32 = 1;
/// 手势轨迹环形缓冲默认槽位数（2 的幂 = 1024，总 SHM 仅 32KB）。
pub const DEFAULT_GESTURE_TRAIL_CAPACITY: usize = 1024;

/// 独立 64 字节缓存行对齐原子计数器，消除多核伪共享。
#[repr(C, align(64))]
pub struct CacheLineAtomicU32 {
    pub value: AtomicU32,
    pub _pad: [u8; 60],
}

impl CacheLineAtomicU32 {
    pub const fn new(val: u32) -> Self {
        Self {
            value: AtomicU32::new(val),
            _pad: [0u8; 60],
        }
    }
}

/// 跨进程 64 字节共享输入协调块（offset 0/4/8/12/16/24 与 `SharedInputCoherenceBlock` 100% 二进制对齐）。
#[repr(C, align(64))]
pub struct SharedInputCoherenceBlock {
    /// offset 0: 魔数 `0x5433_4943` ("T3IC")
    pub magic: AtomicU32,
    /// offset 4: 协议版本 `1`
    pub version: AtomicU32,
    /// offset 8: 客户端单写标志位（如 QuickSwitch 活跃/搜索锁）
    pub flags: AtomicU32,
    /// offset 12: P1 宿主单写标志位（截屏/模态状态）
    pub host_flags: AtomicU32,
    /// offset 16: Alt 组合键消费序号
    pub alt_combo_seq: AtomicU64,
    /// offset 24: P1 原子写入的 `InputContextBits` 低 64 位镜像（供 P3 1ns 原子只读）
    pub host_context_bits: AtomicU64,
    /// offset 32..63: 缓存行填充至 64 字节
    pub padding: [u8; 32],
}

const _: () = {
    assert!(size_of::<SharedInputCoherenceBlock>() == 64);
    assert!(align_of::<SharedInputCoherenceBlock>() == 64);
    assert!(offset_of!(SharedInputCoherenceBlock, magic) == 0);
    assert!(offset_of!(SharedInputCoherenceBlock, version) == 4);
    assert!(offset_of!(SharedInputCoherenceBlock, flags) == 8);
    assert!(offset_of!(SharedInputCoherenceBlock, host_flags) == 12);
    assert!(offset_of!(SharedInputCoherenceBlock, alt_combo_seq) == 16);
    assert!(offset_of!(SharedInputCoherenceBlock, host_context_bits) == 24);
};

impl SharedInputCoherenceBlock {
    pub const fn new_initialized() -> Self {
        Self {
            magic: AtomicU32::new(IPC_COHERENCE_MAGIC),
            version: AtomicU32::new(IPC_COHERENCE_VERSION),
            flags: AtomicU32::new(0),
            host_flags: AtomicU32::new(0),
            alt_combo_seq: AtomicU64::new(0),
            host_context_bits: AtomicU64::new(0),
            padding: [0u8; 32],
        }
    }
}

/// 输入流事件类型。
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputStreamEventKind {
    MouseMove = 1,
    MouseButtonDown = 2,
    MouseButtonUp = 3,
    MouseWheel = 4,
    KeyDown = 5,
    KeyUp = 6,
}

/// 固定尺寸 32 字节 POD 输入流槽位（1000Hz 指针与按键流零堆分配跨进程传输）。
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputStreamSlot {
    pub seq: u64,
    pub event_kind: u32,
    pub vk_or_button: u32,
    pub x: i32,
    pub y: i32,
    pub delta: i32,
    pub timestamp_ms: u32,
}

const _: () = {
    assert!(size_of::<InputStreamSlot>() == 32);
    assert!(align_of::<InputStreamSlot>() == 8);
};

/// 严格 64 字节缓存行隔离的跨进程无锁 SPSC RingBuffer 头部（3 条缓存行 = 192 字节）。
#[repr(C, align(64))]
pub struct InputStreamRingHeader {
    pub magic: AtomicU32,
    pub version: AtomicU32,
    pub capacity_pow2: u32,
    pub slot_size: u32,
    pub drop_count: AtomicU64,
    pub _meta_pad: [u8; 40],
    pub write_idx: CacheLineAtomicU32,
    pub read_idx: CacheLineAtomicU32,
}

const _: () = {
    assert!(size_of::<InputStreamRingHeader>() == 192);
    assert!(align_of::<InputStreamRingHeader>() == 64);
    assert!(offset_of!(InputStreamRingHeader, write_idx) == 64);
    assert!(offset_of!(InputStreamRingHeader, read_idx) == 128);
};

impl InputStreamRingHeader {
    /// 初始化共享内存头部字段（仅由 P1 宿主持有者调用一次）。
    pub fn init_in_place(&mut self, capacity_pow2: u32) {
        assert!(capacity_pow2 >= 2 && capacity_pow2.is_power_of_two());
        self.capacity_pow2 = capacity_pow2;
        self.slot_size = size_of::<InputStreamSlot>() as u32;
        self.drop_count.store(0, Ordering::Relaxed);
        self.write_idx.value.store(0, Ordering::Relaxed);
        self.read_idx.value.store(0, Ordering::Relaxed);
        self.version
            .store(INPUT_STREAM_RING_VERSION, Ordering::Relaxed);
        self.magic.store(INPUT_STREAM_RING_MAGIC, Ordering::Release);
    }

    pub fn is_valid(&self) -> bool {
        self.magic.load(Ordering::Acquire) == INPUT_STREAM_RING_MAGIC
            && self.version.load(Ordering::Acquire) == INPUT_STREAM_RING_VERSION
            && self.capacity_pow2 >= 2
            && self.capacity_pow2.is_power_of_two()
            && self.slot_size == size_of::<InputStreamSlot>() as u32
    }
}

/// 大载荷 BGRA 帧 / 贴图共享内存头部（64 字节对齐 POD）。
#[repr(C, align(64))]
pub struct FrameShmHeader {
    pub magic: AtomicU32,
    pub version: AtomicU32,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixel_format: u32,
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub color_profile_crc: u32,
    pub payload_bytes: u32,
    pub generation: AtomicU32,
    pub flags: u32,
    pub padding: [u8; 16],
}

const _: () = {
    assert!(size_of::<FrameShmHeader>() == 64);
    assert!(align_of::<FrameShmHeader>() == 64);
};

impl FrameShmHeader {
    pub fn init_bgra(
        &mut self,
        width: u32,
        height: u32,
        stride: u32,
        dpi_x: u32,
        dpi_y: u32,
        color_profile_crc: u32,
    ) {
        self.version.store(FRAME_SHM_VERSION, Ordering::Relaxed);
        self.width = width;
        self.height = height;
        self.stride = stride;
        self.pixel_format = FRAME_PIXEL_FORMAT_BGRA8;
        self.dpi_x = dpi_x;
        self.dpi_y = dpi_y;
        self.color_profile_crc = color_profile_crc;
        self.payload_bytes = stride.saturating_mul(height);
        self.generation.store(1, Ordering::Relaxed);
        self.flags = 0;
        self.padding = [0u8; 16];
        self.magic.store(FRAME_SHM_MAGIC, Ordering::Release);
    }

    pub fn is_valid(&self) -> bool {
        self.magic.load(Ordering::Acquire) == FRAME_SHM_MAGIC
            && self.version.load(Ordering::Acquire) == FRAME_SHM_VERSION
            && self.width > 0
            && self.height > 0
            && self.stride >= self.width.saturating_mul(4)
    }
}

/// 跨进程共享内存环形队列字节总长度。
pub const fn input_stream_shm_total_bytes(capacity_pow2: usize) -> usize {
    size_of::<InputStreamRingHeader>() + capacity_pow2 * size_of::<InputStreamSlot>()
}

/// 标准化共享内存映射名称生成器（带隔离命名空间前缀 + PID + 序号）。
pub fn input_stream_shm_name(ns_prefix: &str, pid: u32, seq: u64) -> String {
    format!(r"Local\{ns_prefix}_InputStream_{pid}_{seq}")
}

pub fn frame_shm_name(ns_prefix: &str, pid: u32, frame_id: u64) -> String {
    format!(r"Local\{ns_prefix}_FrameShm_{pid}_{frame_id}")
}

pub fn pin_shm_name(ns_prefix: &str, pid: u32, pin_id: u64) -> String {
    format!(r"Local\{ns_prefix}_PinShm_{pid}_{pin_id}")
}

/// 手势高频轨迹点无锁 SPSC 共享内存名称（供 P1 `t3k-gesture-dispatch` -> P3 `t3k-gesture-render` 直通）。
pub fn gesture_trail_shm_name(ns_prefix: &str, pid: u32) -> String {
    format!(r"Local\{ns_prefix}_GestureTrailShm_{pid}")
}

/// 手势高频轨迹点直唤 Win32 Auto-Reset Event 名称（配合 `gesture_trail_shm_name` 消除管道排队与 JSON 序列化）。
pub fn gesture_trail_wake_event_name(ns_prefix: &str, pid: u32) -> String {
    format!(r"Local\{ns_prefix}_GestureTrailWake_{pid}")
}

/// 固定尺寸 32 字节 POD 手势轨迹点槽位（零堆分配、零 JSON 跨进程直写）。
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GestureTrailShmSlot {
    pub epoch: u64,
    pub x: i32,
    pub y: i32,
    pub flags: u32,
    pub timestamp_ms: u32,
    pub _reserved: [u32; 2],
}

const _: () = {
    assert!(size_of::<GestureTrailShmSlot>() == 32);
    assert!(align_of::<GestureTrailShmSlot>() == 8);
};

/// 手势轨迹点无锁 SPSC 环形队列字节总长度。
pub const fn gesture_trail_shm_total_bytes(capacity_pow2: usize) -> usize {
    size_of::<InputStreamRingHeader>() + capacity_pow2 * size_of::<GestureTrailShmSlot>()
}

/// 手势轨迹点无锁跨进程 SPSC 环形队列视图（单生产 P1 `t3k-gesture-dispatch` -> 单消费 P3 `t3k-gesture-render`）。
pub struct GestureTrailRingView {
    base: NonNull<u8>,
    capacity: u32,
}

unsafe impl Send for GestureTrailRingView {}
unsafe impl Sync for GestureTrailRingView {}

impl GestureTrailRingView {
    /// 初始化一块已分配且 64B 对齐的共享内存作为手势轨迹 SPSC 环。
    ///
    /// # Safety
    /// 调用方须保证 `base` 至少有 `gesture_trail_shm_total_bytes(capacity_pow2)` 字节且 64B 对齐。
    pub unsafe fn init_in_buffer(base: NonNull<u8>, capacity_pow2: u32) -> Result<Self, String> {
        if !capacity_pow2.is_power_of_two() || capacity_pow2 < 2 {
            return Err("capacity_pow2 must be a power of 2 >= 2".to_string());
        }
        if !(base.as_ptr() as usize).is_multiple_of(64) {
            return Err("GestureTrailRingView base must be 64-byte aligned".to_string());
        }
        let header = unsafe { &mut *(base.as_ptr() as *mut InputStreamRingHeader) };
        header.capacity_pow2 = capacity_pow2;
        header.slot_size = size_of::<GestureTrailShmSlot>() as u32;
        header.drop_count.store(0, Ordering::Relaxed);
        header.write_idx.value.store(0, Ordering::Relaxed);
        header.read_idx.value.store(0, Ordering::Relaxed);
        header
            .version
            .store(GESTURE_TRAIL_RING_VERSION, Ordering::Relaxed);
        header
            .magic
            .store(GESTURE_TRAIL_RING_MAGIC, Ordering::Release);
        Ok(Self {
            base,
            capacity: capacity_pow2,
        })
    }

    /// 挂载到已初始化的手势轨迹共享内存缓冲。
    ///
    /// # Safety
    /// 调用方须保证 `base` 指向合法映射视图并在本视图存活期间有效。
    pub unsafe fn attach(base: NonNull<u8>) -> Result<Self, String> {
        if !(base.as_ptr() as usize).is_multiple_of(64) {
            return Err("GestureTrailRingView base must be 64-byte aligned".to_string());
        }
        let header = unsafe { &*(base.as_ptr() as *const InputStreamRingHeader) };
        if header.magic.load(Ordering::Acquire) != GESTURE_TRAIL_RING_MAGIC
            || header.version.load(Ordering::Acquire) != GESTURE_TRAIL_RING_VERSION
            || !header.capacity_pow2.is_power_of_two()
            || header.capacity_pow2 < 2
            || header.slot_size != size_of::<GestureTrailShmSlot>() as u32
        {
            return Err("invalid GestureTrailRingHeader magic/version".to_string());
        }
        Ok(Self {
            base,
            capacity: header.capacity_pow2,
        })
    }

    #[inline]
    fn header(&self) -> &InputStreamRingHeader {
        unsafe { &*(self.base.as_ptr() as *const InputStreamRingHeader) }
    }

    #[inline]
    fn slots_ptr(&self) -> *mut GestureTrailShmSlot {
        unsafe {
            self.base
                .as_ptr()
                .add(size_of::<InputStreamRingHeader>()) as *mut GestureTrailShmSlot
        }
    }

    /// 无锁写入一条轨迹点（满载覆写最旧点，绝不阻塞高优输入线程）。
    #[inline]
    pub fn push_overwrite(&self, slot: GestureTrailShmSlot) {
        let hdr = self.header();
        let mask = self.capacity - 1;
        let w = hdr.write_idx.value.load(Ordering::Relaxed);
        let r = hdr.read_idx.value.load(Ordering::Acquire);
        if w.wrapping_sub(r) >= self.capacity {
            let next_r = w.wrapping_sub(self.capacity).wrapping_add(1);
            hdr.read_idx.value.store(next_r, Ordering::Release);
            hdr.drop_count.fetch_add(1, Ordering::Relaxed);
        }
        unsafe {
            self.slots_ptr().add((w & mask) as usize).write(slot);
        }
        hdr.write_idx
            .value
            .store(w.wrapping_add(1), Ordering::Release);
    }

    /// 无锁弹出一条轨迹点。
    #[inline]
    pub fn pop(&self) -> Option<GestureTrailShmSlot> {
        let hdr = self.header();
        let mask = self.capacity - 1;
        let w = hdr.write_idx.value.load(Ordering::Acquire);
        let mut r = hdr.read_idx.value.load(Ordering::Relaxed);
        if w == r {
            return None;
        }
        if w.wrapping_sub(r) > self.capacity {
            r = w.wrapping_sub(self.capacity);
        }
        let slot = unsafe { self.slots_ptr().add((r & mask) as usize).read() };
        hdr.read_idx
            .value
            .store(r.wrapping_add(1), Ordering::Release);
        Some(slot)
    }

    #[inline]
    pub fn len(&self) -> u32 {
        let hdr = self.header();
        let w = hdr.write_idx.value.load(Ordering::Acquire);
        let r = hdr.read_idx.value.load(Ordering::Acquire);
        w.wrapping_sub(r).min(self.capacity)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// 跨进程 Win32 命名自动重置事件（带当前用户 + Medium-IL SACL，支持高权限 P1 直唤 Medium-IL P3）。
pub struct NamedWakeEvent {
    handle: HANDLE,
}

unsafe impl Send for NamedWakeEvent {}
unsafe impl Sync for NamedWakeEvent {}

impl NamedWakeEvent {
    /// P1 创建命名 Auto-Reset Event。
    pub fn create_named(name: &str) -> Result<Self, String> {
        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        struct ScopedSd(PSECURITY_DESCRIPTOR);
        impl Drop for ScopedSd {
            fn drop(&mut self) {
                if !self.0.0.is_null() {
                    unsafe {
                        let _ = LocalFree(Some(HLOCAL(self.0.0)));
                    }
                    self.0.0 = null_mut();
                }
            }
        }
        let mut scoped_sd = ScopedSd(PSECURITY_DESCRIPTOR::default());
        let mut sa_opt: Option<SECURITY_ATTRIBUTES> = None;
        if let Ok(sid) = query_current_process_user_sid() {
            let sddl = build_current_user_pipe_sddl(&sid, true);
            let wide_sddl: Vec<u16> = OsStr::new(&sddl)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut raw_sd = PSECURITY_DESCRIPTOR::default();
            if unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    PCWSTR(wide_sddl.as_ptr()),
                    SDDL_REVISION_1,
                    &mut raw_sd,
                    None,
                )
            }
            .is_ok()
                && !raw_sd.0.is_null()
            {
                scoped_sd.0 = raw_sd;
                sa_opt = Some(SECURITY_ATTRIBUTES {
                    nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                    lpSecurityDescriptor: scoped_sd.0.0,
                    bInheritHandle: false.into(),
                });
            }
        }

        let handle = unsafe {
            CreateEventW(
                sa_opt.as_ref().map(|sa| sa as *const SECURITY_ATTRIBUTES),
                false,
                false,
                PCWSTR(wide.as_ptr()),
            )
            .map_err(|e| format!("CreateEventW({name}) failed: {e}"))?
        };
        if handle.is_invalid() || handle.0.is_null() {
            return Err(format!("CreateEventW({name}) returned invalid handle"));
        }
        Ok(Self { handle })
    }

    /// P3 打开已由 P1 创建的命名事件（仅需 `SYNCHRONIZE | EVENT_MODIFY_STATE` 最小权限）。
    pub fn open_named(name: &str) -> Result<Self, String> {
        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let access = SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000 | EVENT_MODIFY_STATE.0);
        let handle = unsafe {
            OpenEventW(access, false, PCWSTR(wide.as_ptr()))
                .map_err(|e| format!("OpenEventW({name}) failed: {e}"))?
        };
        if handle.is_invalid() || handle.0.is_null() {
            return Err(format!("OpenEventW({name}) returned invalid handle"));
        }
        Ok(Self { handle })
    }

    #[inline]
    pub fn signal(&self) {
        if !self.handle.is_invalid() && !self.handle.0.is_null() {
            unsafe {
                let _ = SetEvent(self.handle);
            }
        }
    }

    #[inline]
    pub fn raw_handle(&self) -> HANDLE {
        self.handle
    }
}

impl Drop for NamedWakeEvent {
    fn drop(&mut self) {
        if !self.handle.is_invalid() && !self.handle.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
            self.handle = HANDLE::default();
        }
    }
}

/// 无锁跨进程 SPSC 环形队列安全视图（支持满载丢弃最旧策略与 `u32` 回绕安全）。
pub struct InputStreamRingView {
    base: NonNull<u8>,
    capacity: u32,
}

unsafe impl Send for InputStreamRingView {}
unsafe impl Sync for InputStreamRingView {}

impl InputStreamRingView {
    /// 初始化一块已分配且 64B 对齐的内存区作为 SPSC 环形缓冲。
    ///
    /// # Safety
    /// 调用方须保证 `base` 至少有 `input_stream_shm_total_bytes(capacity_pow2)` 字节且 64B 对齐。
    pub unsafe fn init_in_buffer(base: NonNull<u8>, capacity_pow2: u32) -> Result<Self, String> {
        if !capacity_pow2.is_power_of_two() || capacity_pow2 < 2 {
            return Err("capacity_pow2 must be a power of 2 >= 2".to_string());
        }
        if !(base.as_ptr() as usize).is_multiple_of(64) {
            return Err("InputStreamRingView base must be 64-byte aligned".to_string());
        }
        let header = unsafe { &mut *(base.as_ptr() as *mut InputStreamRingHeader) };
        header.init_in_place(capacity_pow2);
        Ok(Self {
            base,
            capacity: capacity_pow2,
        })
    }

    /// 挂载到已初始化的共享内存缓冲。
    ///
    /// # Safety
    /// 调用方须保证 `base` 指向合法有效的映射视图并在本视图存活期间保持映射。
    pub unsafe fn attach(base: NonNull<u8>) -> Result<Self, String> {
        if !(base.as_ptr() as usize).is_multiple_of(64) {
            return Err("InputStreamRingView base must be 64-byte aligned".to_string());
        }
        let header = unsafe { &*(base.as_ptr() as *const InputStreamRingHeader) };
        if !header.is_valid() {
            return Err("invalid InputStreamRingHeader magic/version".to_string());
        }
        Ok(Self {
            base,
            capacity: header.capacity_pow2,
        })
    }

    #[inline]
    fn header(&self) -> &InputStreamRingHeader {
        unsafe { &*(self.base.as_ptr() as *const InputStreamRingHeader) }
    }

    #[inline]
    fn slots_ptr(&self) -> *mut InputStreamSlot {
        unsafe {
            self.base
                .as_ptr()
                .add(size_of::<InputStreamRingHeader>()) as *mut InputStreamSlot
        }
    }

    /// 生产者推入槽位（无阻塞；满载时执行丢弃最旧策略并递增 `drop_count`）。
    #[inline]
    pub fn push_overwrite(&self, slot: InputStreamSlot) {
        let hdr = self.header();
        let mask = self.capacity - 1;
        let w = hdr.write_idx.value.load(Ordering::Relaxed);
        let r = hdr.read_idx.value.load(Ordering::Acquire);
        if w.wrapping_sub(r) >= self.capacity {
            // 通知消费者丢弃最旧槽位
            let next_r = w.wrapping_sub(self.capacity).wrapping_add(1);
            hdr.read_idx.value.store(next_r, Ordering::Release);
            hdr.drop_count.fetch_add(1, Ordering::Relaxed);
        }
        unsafe {
            let dst = self.slots_ptr().add((w & mask) as usize);
            dst.write(slot);
        }
        hdr.write_idx
            .value
            .store(w.wrapping_add(1), Ordering::Release);
    }

    /// 消费者弹出最旧未读槽位。
    #[inline]
    pub fn pop(&self) -> Option<InputStreamSlot> {
        let hdr = self.header();
        let mask = self.capacity - 1;
        let w = hdr.write_idx.value.load(Ordering::Acquire);
        let mut r = hdr.read_idx.value.load(Ordering::Relaxed);
        if w == r {
            return None;
        }
        // 防生产者高速覆写导致 r 滞后超过 capacity
        if w.wrapping_sub(r) > self.capacity {
            r = w.wrapping_sub(self.capacity);
        }
        let slot = unsafe { self.slots_ptr().add((r & mask) as usize).read() };
        hdr.read_idx
            .value
            .store(r.wrapping_add(1), Ordering::Release);
        Some(slot)
    }

    pub fn drop_count(&self) -> u64 {
        self.header().drop_count.load(Ordering::Relaxed)
    }

    pub fn len(&self) -> u32 {
        let hdr = self.header();
        let w = hdr.write_idx.value.load(Ordering::Acquire);
        let r = hdr.read_idx.value.load(Ordering::Acquire);
        w.wrapping_sub(r).min(self.capacity)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Win32 RAII 跨进程共享内存段（供 P1 创建托管持久 BGRA 段、P3 只读映射消费）。
pub struct SharedMemoryMapping {
    handle: HANDLE,
    view: *mut u8,
    size: usize,
    writable: bool,
}

unsafe impl Send for SharedMemoryMapping {}
unsafe impl Sync for SharedMemoryMapping {}

impl SharedMemoryMapping {
    /// P1 创建读写命名共享内存段（`CreateFileMappingW` + `MapViewOfFile`，自动附加当前用户 + Medium-IL SACL 允许降权子进程读写）。
    pub fn create_named_rw(name: &str, size: usize) -> Result<Self, String> {
        if size == 0 {
            return Err("shared memory size must be > 0".to_string());
        }
        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let size_hi = ((size as u64) >> 32) as u32;
        let size_lo = (size as u64 & 0xffff_ffff) as u32;

        struct ScopedSd(PSECURITY_DESCRIPTOR);
        impl Drop for ScopedSd {
            fn drop(&mut self) {
                if !self.0.0.is_null() {
                    unsafe {
                        let _ = LocalFree(Some(HLOCAL(self.0.0)));
                    }
                    self.0.0 = null_mut();
                }
            }
        }

        let mut scoped_sd = ScopedSd(PSECURITY_DESCRIPTOR::default());
        let mut sa_opt: Option<SECURITY_ATTRIBUTES> = None;
        if let Ok(sid) = query_current_process_user_sid() {
            let sddl = build_current_user_pipe_sddl(&sid, true);
            let wide_sddl: Vec<u16> = OsStr::new(&sddl)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut raw_sd = PSECURITY_DESCRIPTOR::default();
            if unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    PCWSTR(wide_sddl.as_ptr()),
                    SDDL_REVISION_1,
                    &mut raw_sd,
                    None,
                )
            }
            .is_ok()
                && !raw_sd.0.is_null()
            {
                scoped_sd.0 = raw_sd;
                sa_opt = Some(SECURITY_ATTRIBUTES {
                    nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                    lpSecurityDescriptor: scoped_sd.0.0,
                    bInheritHandle: false.into(),
                });
            }
        }

        let hmap = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                sa_opt.as_ref().map(|sa| sa as *const SECURITY_ATTRIBUTES),
                PAGE_READWRITE,
                size_hi,
                size_lo,
                PCWSTR(wide.as_ptr()),
            )
            .map_err(|e| format!("CreateFileMappingW({name}) failed: {e}"))?
        };
        if hmap.is_invalid() || hmap.0.is_null() {
            return Err(format!("CreateFileMappingW({name}) returned invalid handle"));
        }
        let view = unsafe { MapViewOfFile(hmap, FILE_MAP_ALL_ACCESS, 0, 0, size) };
        if view.Value.is_null() {
            unsafe {
                let _ = CloseHandle(hmap);
            }
            return Err(format!("MapViewOfFile({name}) failed"));
        }
        unsafe {
            std::ptr::write_bytes(view.Value as *mut u8, 0, size);
        }
        Ok(Self {
            handle: hmap,
            view: view.Value as *mut u8,
            size,
            writable: true,
        })
    }

    /// 打开既有命名共享内存段（支持 P3 仅以 `FILE_MAP_READ` 只读映射 P1 持有的原始 BGRA 段）。
    pub fn open_named(name: &str, size: usize, writable: bool) -> Result<Self, String> {
        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let access = if writable {
            FILE_MAP_ALL_ACCESS
        } else {
            FILE_MAP_READ
        };
        let hmap = unsafe {
            OpenFileMappingW(access.0, false, PCWSTR(wide.as_ptr()))
                .map_err(|e| format!("OpenFileMappingW({name}) failed: {e}"))?
        };
        if hmap.is_invalid() || hmap.0.is_null() {
            return Err(format!("OpenFileMappingW({name}) returned invalid handle"));
        }
        let view = unsafe { MapViewOfFile(hmap, access, 0, 0, size) };
        if view.Value.is_null() {
            unsafe {
                let _ = CloseHandle(hmap);
            }
            return Err(format!("MapViewOfFile({name}) failed"));
        }
        Ok(Self {
            handle: hmap,
            view: view.Value as *mut u8,
            size,
            writable,
        })
    }

    #[inline]
    pub fn as_ptr(&self) -> *const u8 {
        self.view
    }

    #[inline]
    pub fn as_mut_ptr(&mut self) -> Option<*mut u8> {
        if self.writable {
            Some(self.view)
        } else {
            None
        }
    }

    #[inline]
    pub const fn len(&self) -> usize {
        self.size
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.size == 0
    }
}

impl Drop for SharedMemoryMapping {
    fn drop(&mut self) {
        if !self.view.is_null() {
            unsafe {
                let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.view.cast(),
                });
            }
            self.view = null_mut();
        }
        if self.handle != INVALID_HANDLE_VALUE && !self.handle.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
            self.handle = INVALID_HANDLE_VALUE;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pod_ring_and_bgra_frame_shm_work_across_rw_host_and_ro_client_views() {
        let pid = std::process::id();
        let ring_name = input_stream_shm_name("Tools3000RustDev", pid, 99);
        let total = input_stream_shm_total_bytes(16);

        let mut host_shm = SharedMemoryMapping::create_named_rw(&ring_name, total).unwrap();
        let host_base = NonNull::new(host_shm.as_mut_ptr().unwrap()).unwrap();
        let producer = unsafe { InputStreamRingView::init_in_buffer(host_base, 16) }.unwrap();

        // 客户端（如 P3 Overlay）打开同一 SHM 视图消费
        let mut client_shm = SharedMemoryMapping::open_named(&ring_name, total, true).unwrap();
        let client_base = NonNull::new(client_shm.as_mut_ptr().unwrap()).unwrap();
        let consumer = unsafe { InputStreamRingView::attach(client_base) }.unwrap();

        // 连续推入 20 条（容量 16），最老 4 条被丢弃并准确累计 drop_count
        for i in 1..=20u64 {
            producer.push_overwrite(InputStreamSlot {
                seq: i,
                event_kind: InputStreamEventKind::MouseMove as u32,
                vk_or_button: 0,
                x: i as i32 * 10,
                y: i as i32 * 20,
                delta: 0,
                timestamp_ms: i as u32,
            });
        }
        assert_eq!(producer.drop_count(), 4);
        assert_eq!(consumer.len(), 16);
        let first = consumer.pop().unwrap();
        assert_eq!(first.seq, 5);
        assert_eq!(first.x, 50);

        // 大载荷 BGRA 帧头：P1 持有读写段，P3 仅以只读 FILE_MAP_READ 映射，P3 掉线不丢像素
        let frame_name = frame_shm_name("Tools3000RustDev", pid, 7);
        let frame_bytes = size_of::<FrameShmHeader>() + 4 * 2 * 4;
        let mut p1_frame = SharedMemoryMapping::create_named_rw(&frame_name, frame_bytes).unwrap();
        unsafe {
            let hdr = &mut *(p1_frame.as_mut_ptr().unwrap() as *mut FrameShmHeader);
            hdr.init_bgra(2, 2, 8, 96, 96, 0x1234_5678);
            let pixels = p1_frame
                .as_mut_ptr()
                .unwrap()
                .add(size_of::<FrameShmHeader>());
            std::ptr::copy_nonoverlapping([10u8, 20, 30, 255].as_ptr(), pixels, 4);
        }

        let p3_ro = SharedMemoryMapping::open_named(&frame_name, frame_bytes, false).unwrap();
        unsafe {
            let hdr = &*(p3_ro.as_ptr() as *const FrameShmHeader);
            assert!(hdr.is_valid());
            assert_eq!(hdr.width, 2);
            assert_eq!(hdr.payload_bytes, 16);
            let px0 = std::slice::from_raw_parts(
                p3_ro.as_ptr().add(size_of::<FrameShmHeader>()),
                4,
            );
            assert_eq!(px0, &[10, 20, 30, 255]);
        }
        drop(p3_ro);
        // P3 释放后，P1 持有的原始 BGRA SHM 100% 存活可立即被重建后的 P3 重新映射
        let p3_reattached = SharedMemoryMapping::open_named(&frame_name, frame_bytes, false).unwrap();
        unsafe {
            let hdr = &*(p3_reattached.as_ptr() as *const FrameShmHeader);
            assert_eq!(hdr.color_profile_crc, 0x1234_5678);
        }
    }

    #[test]
    fn gesture_trail_shm_ring_and_named_wake_event_roundtrip() {
        let pid = std::process::id();
        let shm_name = gesture_trail_shm_name("Tools3000RustDev", pid);
        let ev_name = gesture_trail_wake_event_name("Tools3000RustDev", pid);
        let total = gesture_trail_shm_total_bytes(32);

        let mut host_shm = SharedMemoryMapping::create_named_rw(&shm_name, total).unwrap();
        let host_base = NonNull::new(host_shm.as_mut_ptr().unwrap()).unwrap();
        let producer = unsafe { GestureTrailRingView::init_in_buffer(host_base, 32) }.unwrap();
        let host_ev = NamedWakeEvent::create_named(&ev_name).unwrap();

        let mut client_shm = SharedMemoryMapping::open_named(&shm_name, total, true).unwrap();
        let client_base = NonNull::new(client_shm.as_mut_ptr().unwrap()).unwrap();
        let consumer = unsafe { GestureTrailRingView::attach(client_base) }.unwrap();
        let client_ev = NamedWakeEvent::open_named(&ev_name).unwrap();

        producer.push_overwrite(GestureTrailShmSlot {
            epoch: 42,
            x: 1234,
            y: 567,
            flags: 0,
            timestamp_ms: 999,
            _reserved: [0; 2],
        });
        host_ev.signal();

        let wait = unsafe {
            windows::Win32::System::Threading::WaitForSingleObject(client_ev.raw_handle(), 100)
        };
        assert_eq!(wait.0, 0);
        let got = consumer.pop().expect("pop gesture trail slot");
        assert_eq!(got.epoch, 42);
        assert_eq!(got.x, 1234);
        assert_eq!(got.y, 567);
        assert!(consumer.is_empty());
    }
}
