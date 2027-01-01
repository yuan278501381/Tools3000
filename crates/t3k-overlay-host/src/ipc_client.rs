//! P3 <-> P1 三通道 IPC 客户端 (`ipc_client.rs`)。
//!
//! 严格对齐 SPEC §2.4：
//! 1. **通道 1（控制面）**：复用 `tools3000_ipc_client` 解析 `--pipe <prefix> --parent-pid <pid> --app-dir <dir>`
//!    并连接 P1 OVERLAPPED `_c2h`/`_h2c` 双单向命名管道，支持 `hello`/`ping`/`cmd`/`rpc`/`event`/`shutdown`
//!    与 `theme:snapshotChanged` / `capabilities:changed` / `overlay.restoreLedger`；
//! 2. **通道 2（实时流面）**：只读映射 `t3k_ipc::shm_ring` 的 `SharedInputCoherenceBlock`（1ns 原子读 P1
//!    `host_context_bits`）与 `InputStreamRingView`（零排队延迟接收 1000Hz 指针与按键流，**0 `t3k-hooks` 依赖**）；
//! 3. **通道 3（大载荷面）**：以 `FILE_MAP_READ` 只读映射 P1 持有的 `CreateFileMappingW` BGRA SHM 帧/贴图句柄
//!    (`FrameShmHeader`)，支持 `overlay.restoreLedger` 零磁盘 PNG 解码 `<= 50 ms` 原地重建；
//! 4. **Rule-H1 隔离委托**：所有 Shell 对话框 / 右键菜单 / OLE 拖放 / OCR / 消除 / 录屏编码一律经 IPC
//!    委托 P1 -> P4 `Tools3000_Worker.exe`。

use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_graphics::{ImageBuf, PixelFormat};
use t3k_system::resource_profile::{
    AdaptiveResourceBudgets, HostHardwareSnapshot, ResourceProfileSnapshot,
};
use t3k_ipc::{
    FRAME_PIXEL_FORMAT_BGRA8, FrameShmHeader, InputStreamRingView, InputStreamSlot,
    SharedInputCoherenceBlock, SharedMemoryMapping, input_stream_shm_name,
    input_stream_shm_total_bytes, DEFAULT_INPUT_STREAM_CAPACITY,
};
use t3k_logging::{t3k_info, t3k_warn};
use tools3000_ipc_client::{
    HostEnvelope, PipeSessionHandle, call_rpc, emit_event, parse_host_pipe_args,
    register_target_handler, send_envelope, start_duplex_pipe_session,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::{
    FILE_MAP_READ, MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    OpenFileMappingW, UnmapViewOfFile, VirtualQuery,
};
use windows::core::PCWSTR;

use crate::theme_sync::OverlayThemeHub;

pub type TrimMemoryHook = Arc<dyn Fn() + Send + Sync>;
pub type ResourceProfileHook = Arc<dyn Fn(&ResourceProfileSnapshot) + Send + Sync>;

static P3_RESOURCE_PROFILE: OnceLock<RwLock<ResourceProfileSnapshot>> = OnceLock::new();
static P3_TRIM_MEMORY_REQUESTED: AtomicBool = AtomicBool::new(false);
static P3_TRIM_MEMORY_HOOKS: OnceLock<Mutex<Vec<TrimMemoryHook>>> = OnceLock::new();
static P3_RESOURCE_PROFILE_HOOKS: OnceLock<Mutex<Vec<ResourceProfileHook>>> = OnceLock::new();

fn p3_resource_profile_slot() -> &'static RwLock<ResourceProfileSnapshot> {
    P3_RESOURCE_PROFILE.get_or_init(|| {
        let hw = HostHardwareSnapshot::probe_base();
        let app_data_on_hdd = hw.system_drive_rotational;
        RwLock::new(ResourceProfileSnapshot::from_hardware(&hw, app_data_on_hdd))
    })
}

/// 读取当前 P3 进程缓存的硬件自适应资源档位快照。
pub fn current_resource_profile_snapshot() -> ResourceProfileSnapshot {
    p3_resource_profile_slot()
        .read()
        .map(|g| g.clone())
        .unwrap_or_else(|p| p.into_inner().clone())
}

/// 读取当前 P3 进程生效的资源预算阈值（含 `overlay_compositor_idle_release_ms` 等）。
pub fn current_resource_profile_budgets() -> AdaptiveResourceBudgets {
    current_resource_profile_snapshot().budgets
}

/// 读取 DComp / D3D11 合成器闲置释放阈值（毫秒：15_000 / 25_000 / 45_000）。
pub fn overlay_compositor_idle_release_ms() -> u64 {
    u64::from(current_resource_profile_budgets().overlay_compositor_idle_release_ms)
}

/// 查询当前宿主是否命中旋转磁盘（HDD）零换页护栏。
#[allow(dead_code)]
pub fn is_system_drive_rotational() -> bool {
    let snap = current_resource_profile_snapshot();
    snap.hardware.system_drive_rotational
        || snap.app_data_on_hdd
        || snap.budgets.hdd_pagefile_guard_active
}

/// 注册 P3 资源档位更新回调（`system:resourceProfile` 到达时由 IPC 线程触发）。
pub fn register_resource_profile_hook(hook: ResourceProfileHook) {
    let slot = P3_RESOURCE_PROFILE_HOOKS.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut g) = slot.lock() {
        g.push(hook);
    }
}

/// 注册 P3 冷清理回调（`perf:trimMemoryRequested` 到达时触发）。
pub fn register_trim_memory_hook(hook: TrimMemoryHook) {
    let slot = P3_TRIM_MEMORY_HOOKS.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut g) = slot.lock() {
        g.push(hook);
    }
}

/// 原子消费挂起的冷清理请求标志。
pub fn take_trim_memory_requested() -> bool {
    P3_TRIM_MEMORY_REQUESTED.swap(false, Ordering::AcqRel)
}

/// 解析 P1 下发的 `system:resourceProfile` 载荷并刷新进程级缓存与回调。
pub fn apply_resource_profile_payload(payload: &Value) -> Option<ResourceProfileSnapshot> {
    let snap = ResourceProfileSnapshot::from_ipc_payload(payload)?;
    if let Ok(mut g) = p3_resource_profile_slot().write() {
        *g = snap.clone();
    }
    if let Some(slot) = P3_RESOURCE_PROFILE_HOOKS.get()
        && let Ok(g) = slot.lock()
    {
        for hook in g.iter() {
            hook(&snap);
        }
    }
    Some(snap)
}

/// 触发一次 P3 冷清理信号并唤醒 P3 主 UI 消息泵线程。
pub fn trigger_trim_memory_requested() {
    P3_TRIM_MEMORY_REQUESTED.store(true, Ordering::Release);
    if let Some(slot) = P3_TRIM_MEMORY_HOOKS.get()
        && let Ok(g) = slot.lock()
    {
        for hook in g.iter() {
            hook();
        }
    }
    crate::ipc_dispatch::wake_main_ui_thread();
}

/// 从 P1 BGRA 共享内存段零拷贝读取的帧元数据与像素载荷。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct MappedBgraFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub color_profile_crc: u32,
    pub generation: u32,
    pub image: ImageBuf,
}

/// 通道 3：以 `FILE_MAP_READ` 只读打开 P1 持有的 `CreateFileMappingW` 命名 BGRA SHM 段并校验 `FrameShmHeader`。
///
/// 即使 P3 重启，P1 持有的原始未压缩 BGRA 共享内存段 100% 存活，无需磁盘 PNG 解码！
pub fn read_bgra_frame_from_shm(mapping_name: &str) -> Result<MappedBgraFrame, String> {
    if mapping_name.trim().is_empty() {
        return Err("empty SHM mapping name".to_string());
    }
    let wide: Vec<u16> = OsStr::new(mapping_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let hmap: HANDLE = unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, PCWSTR(wide.as_ptr())) }
        .map_err(|e| format!("OpenFileMappingW({mapping_name}) failed: {e}"))?;
    if hmap == INVALID_HANDLE_VALUE || hmap.0.is_null() {
        return Err(format!("OpenFileMappingW({mapping_name}) returned invalid handle"));
    }

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    let _hg = HandleGuard(hmap);

    // 一次性只读映射完整 SHM 段并校验 RegionSize（减半 MapViewOfFile/UnmapViewOfFile 内核切换）
    let hdr_size = size_of::<FrameShmHeader>();
    let full_view = unsafe { MapViewOfFile(hmap, FILE_MAP_READ, 0, 0, 0) };
    if full_view.Value.is_null() {
        return Err(format!("MapViewOfFile({mapping_name}) failed"));
    }
    struct ViewGuard(MEMORY_MAPPED_VIEW_ADDRESS);
    impl Drop for ViewGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = UnmapViewOfFile(self.0);
            }
        }
    }
    let _vg = ViewGuard(full_view);

    let mut mbi = MEMORY_BASIC_INFORMATION::default();
    let vq_ret = unsafe {
        VirtualQuery(
            Some(full_view.Value),
            &mut mbi,
            size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    if vq_ret == 0 || mbi.RegionSize < hdr_size {
        return Err(format!("VirtualQuery({mapping_name}) smaller than header"));
    }

    let (width, height, stride, pixel_format, dpi_x, dpi_y, crc, payload_bytes, generation, valid) =
        unsafe {
            let hdr = &*(full_view.Value as *const FrameShmHeader);
            (
                hdr.width,
                hdr.height,
                hdr.stride,
                hdr.pixel_format,
                hdr.dpi_x,
                hdr.dpi_y,
                hdr.color_profile_crc,
                hdr.payload_bytes,
                hdr.generation.load(Ordering::Acquire),
                hdr.is_valid(),
            )
        };

    if !valid {
        return Err(format!("invalid FrameShmHeader in {mapping_name}"));
    }
    if pixel_format != FRAME_PIXEL_FORMAT_BGRA8 {
        return Err(format!(
            "unsupported SHM pixel format {pixel_format} in {mapping_name}"
        ));
    }

    let min_payload = (stride as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| "SHM frame dimensions overflow".to_string())?;
    let copy_bytes = (payload_bytes as usize).max(min_payload);
    let total_bytes = hdr_size
        .checked_add(copy_bytes)
        .ok_or_else(|| "SHM mapping size overflow".to_string())?;
    if mbi.RegionSize < total_bytes {
        return Err(format!(
            "SHM mapping too small in {mapping_name}: region={}, need={total_bytes}",
            mbi.RegionSize
        ));
    }

    let mut image = ImageBuf::new_zeroed(width, height, PixelFormat::Bgra8Straight)
        .ok_or_else(|| "allocate ImageBuf failed for SHM frame".to_string())?;
    let dst_stride = image.stride();
    let src_base = unsafe { (full_view.Value as *const u8).add(hdr_size) };
    let row_copy = (width as usize) * 4;
    if (stride as usize) == dst_stride && row_copy == dst_stride {
        let total_px = dst_stride * (height as usize);
        let dst_bytes = image.as_bytes_mut();
        if total_px > 0 && dst_bytes.len() >= total_px {
            unsafe {
                std::ptr::copy_nonoverlapping(src_base, dst_bytes.as_mut_ptr(), total_px);
            }
        }
    } else {
        for y in 0..height as usize {
            let src_row =
                unsafe { std::slice::from_raw_parts(src_base.add(y * stride as usize), row_copy) };
            let dst_row = &mut image.as_bytes_mut()[y * dst_stride..y * dst_stride + row_copy];
            dst_row.copy_from_slice(src_row);
        }
    }

    Ok(MappedBgraFrame {
        width,
        height,
        stride,
        dpi_x,
        dpi_y,
        color_profile_crc: crc,
        generation,
        image,
    })
}

/// 通道 2a：P1 共享输入协调块只读映射（1ns 原子读 P1 `host_context_bits`，绝对 0 钩子）。
pub struct CoherenceBlockReader {
    mapping: Option<SharedMemoryMapping>,
}

impl CoherenceBlockReader {
    pub fn open_for_parent(ns_prefix: &str, parent_pid: u32) -> Self {
        if parent_pid == 0 {
            return Self { mapping: None };
        }
        let candidates = [
            format!(r"Local\{ns_prefix}_InputCoherence_{parent_pid}"),
            format!(r"Local\Tools3000_WK_Coherence_{parent_pid}"),
        ];
        for name in candidates {
            if let Ok(m) =
                SharedMemoryMapping::open_named(&name, size_of::<SharedInputCoherenceBlock>(), false)
            {
                return Self { mapping: Some(m) };
            }
        }
        Self { mapping: None }
    }

    #[allow(dead_code)]
    pub fn from_mapping(mapping: SharedMemoryMapping) -> Self {
        Self {
            mapping: Some(mapping),
        }
    }

    #[inline]
    pub fn is_attached(&self) -> bool {
        self.mapping.is_some()
    }

    /// 1ns 无锁原子读取 P1 `host_context_bits`。
    #[inline]
    pub fn read_host_context_bits(&self) -> u64 {
        let Some(ref m) = self.mapping else {
            return 0;
        };
        if m.len() < size_of::<SharedInputCoherenceBlock>() {
            return 0;
        }
        unsafe {
            let blk = &*(m.as_ptr() as *const SharedInputCoherenceBlock);
            blk.host_context_bits.load(Ordering::Acquire)
        }
    }

    /// 1ns 无锁原子读取 P1 `host_flags`。
    #[allow(dead_code)]
    #[inline]
    pub fn read_host_flags(&self) -> u32 {
        let Some(ref m) = self.mapping else {
            return 0;
        };
        if m.len() < size_of::<SharedInputCoherenceBlock>() {
            return 0;
        }
        unsafe {
            let blk = &*(m.as_ptr() as *const SharedInputCoherenceBlock);
            blk.host_flags.load(Ordering::Acquire)
        }
    }

    #[inline]
    pub fn host_context_bits(&self) -> u32 {
        self.read_host_context_bits() as u32
    }
}

/// 通道 2b：跨进程 1000Hz 输入流环形队列消费端（`t3k_ipc::shm_ring::InputStreamRingView`）。
pub struct InputStreamConsumer {
    _mapping: SharedMemoryMapping,
    view: InputStreamRingView,
}

impl InputStreamConsumer {
    pub fn attach_for_parent(ns_prefix: &str, parent_pid: u32, seq: u64) -> Result<Self, String> {
        let name = input_stream_shm_name(ns_prefix, parent_pid, seq);
        let total = input_stream_shm_total_bytes(DEFAULT_INPUT_STREAM_CAPACITY);
        // 消费者更新 read_idx 需要可写映射（与 P1 SPSC 无锁单写者隔离）
        let mut mapping = SharedMemoryMapping::open_named(&name, total, true)?;
        let mapped_len = mapping.len();
        let ptr = mapping
            .as_mut_ptr()
            .and_then(NonNull::new)
            .ok_or_else(|| "InputStream mapping pointer null".to_string())?;
        let view = unsafe { InputStreamRingView::attach(ptr, mapped_len)? };
        Ok(Self {
            _mapping: mapping,
            view,
        })
    }

    /// 批量排空当前队列中的所有 1000Hz 指针/按键事件。
    pub fn drain_slots(&self, max_items: usize) -> Vec<InputStreamSlot> {
        let mut out = Vec::with_capacity(max_items.min(64));
        for _ in 0..max_items {
            match self.view.pop() {
                Some(slot) => out.push(slot),
                None => break,
            }
        }
        out
    }

    pub fn pending_len(&self) -> u32 {
        self.view.len()
    }
}

/// 通道 1 控制面命令分发回调。
pub type OverlayCommandCallback = Arc<dyn Fn(&HostEnvelope) + Send + Sync + 'static>;

/// 解析后的 P3 命令行启动参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayStartupArgs {
    pub pipe_prefix: Option<String>,
    pub c2h_pipe: Option<String>,
    pub h2c_pipe: Option<String>,
    pub parent_pid: u32,
    pub app_dir: Option<String>,
    pub managed_wm_mode: bool,
    pub config_path: Option<String>,
    pub probe_window: Option<String>,
    pub headless_smoke: bool,
    pub namespace: Option<String>,
    pub snapshot_phase2: Option<String>,
    pub snapshot_phase3: Option<String>,
    pub snapshot_phase4: Option<String>,
    pub file_locksmith_path: Option<String>,
}

pub fn parse_overlay_startup_args<I, S>(args: I) -> OverlayStartupArgs
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let list: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let pipe_parsed = parse_host_pipe_args(list.iter().map(String::as_str));
    let mut out = OverlayStartupArgs {
        pipe_prefix: None,
        c2h_pipe: pipe_parsed.as_ref().map(|p| p.c2h_pipe.clone()),
        h2c_pipe: pipe_parsed.as_ref().map(|p| p.h2c_pipe.clone()),
        parent_pid: pipe_parsed.as_ref().map(|p| p.parent_pid).unwrap_or(0),
        app_dir: None,
        managed_wm_mode: false,
        config_path: None,
        probe_window: None,
        headless_smoke: false,
        namespace: None,
        snapshot_phase2: None,
        snapshot_phase3: None,
        snapshot_phase4: None,
        file_locksmith_path: None,
    };

    let mut i = 0;
    while i < list.len() {
        match list[i].as_str() {
            "--pipe" if i + 1 < list.len() => {
                out.pipe_prefix = Some(list[i + 1].clone());
                i += 2;
            }
            "--app-dir" if i + 1 < list.len() => {
                out.app_dir = Some(list[i + 1].clone());
                i += 2;
            }
            "--managed" => {
                out.managed_wm_mode = true;
                i += 1;
            }
            "--config" if i + 1 < list.len() => {
                out.config_path = Some(list[i + 1].clone());
                i += 2;
            }
            "--probe-window" if i + 1 < list.len() => {
                out.probe_window = Some(list[i + 1].clone());
                i += 2;
            }
            "--headless-smoke" => {
                out.headless_smoke = true;
                i += 1;
            }
            "--namespace" if i + 1 < list.len() => {
                out.namespace = Some(list[i + 1].clone());
                i += 2;
            }
            s if s.starts_with("--namespace=") => {
                let val = s.trim_start_matches("--namespace=");
                if !val.is_empty() {
                    out.namespace = Some(val.to_string());
                }
                i += 1;
            }
            "--snapshot-phase2" if i + 1 < list.len() => {
                out.snapshot_phase2 = Some(list[i + 1].clone());
                i += 2;
            }
            s if s.starts_with("--snapshot-phase2=") => {
                let val = s.trim_start_matches("--snapshot-phase2=");
                if !val.is_empty() {
                    out.snapshot_phase2 = Some(val.to_string());
                }
                i += 1;
            }
            "--snapshot-phase3" => {
                if i + 1 < list.len() && !list[i + 1].starts_with("--") {
                    out.snapshot_phase3 = Some(list[i + 1].clone());
                    i += 2;
                } else {
                    out.snapshot_phase3 = Some(r".sandbox\phase3_visual_check".to_string());
                    i += 1;
                }
            }
            s if s.starts_with("--snapshot-phase3=") => {
                let val = s.trim_start_matches("--snapshot-phase3=");
                out.snapshot_phase3 = Some(if val.is_empty() {
                    r".sandbox\phase3_visual_check".to_string()
                } else {
                    val.to_string()
                });
                i += 1;
            }
            "--snapshot-phase4" => {
                if i + 1 < list.len() && !list[i + 1].starts_with("--") {
                    out.snapshot_phase4 = Some(list[i + 1].clone());
                    i += 2;
                } else {
                    out.snapshot_phase4 = Some(r".sandbox\phase4_visual_check".to_string());
                    i += 1;
                }
            }
            s if s.starts_with("--snapshot-phase4=") => {
                let val = s.trim_start_matches("--snapshot-phase4=");
                out.snapshot_phase4 = Some(if val.is_empty() {
                    r".sandbox\phase4_visual_check".to_string()
                } else {
                    val.to_string()
                });
                i += 1;
            }
            "--file-locksmith" | "--locksmith" => {
                if i + 1 < list.len() && !list[i + 1].starts_with("--") {
                    out.file_locksmith_path = Some(list[i + 1].clone());
                    i += 2;
                } else {
                    out.file_locksmith_path = Some(String::new());
                    i += 1;
                }
            }
            s if s.starts_with("--file-locksmith=") || s.starts_with("--locksmith=") => {
                let val = s
                    .strip_prefix("--file-locksmith=")
                    .or_else(|| s.strip_prefix("--locksmith="))
                    .unwrap_or("");
                out.file_locksmith_path = Some(val.to_string());
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// P1 -> P4 Worker 隔离委托请求载荷。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerDelegationRequest {
    pub worker_mode: String,
    pub action: String,
    pub params: Value,
}

/// P3 统一三通道 IPC 会话管理器。
pub struct OverlayIpcClient {
    pipe_session: Mutex<Option<PipeSessionHandle>>,
    coherence: Mutex<Option<CoherenceBlockReader>>,
    input_stream: Mutex<Option<InputStreamConsumer>>,
    parent_identity: Mutex<(u32, String)>,
    shutdown_requested: Arc<AtomicBool>,
    command_handler: Mutex<Option<OverlayCommandCallback>>,
}

impl OverlayIpcClient {
    pub fn global() -> &'static Self {
        static INST: OnceLock<OverlayIpcClient> = OnceLock::new();
        INST.get_or_init(|| Self {
            pipe_session: Mutex::new(None),
            coherence: Mutex::new(None),
            input_stream: Mutex::new(None),
            parent_identity: Mutex::new((0, "Tools3000".to_string())),
            shutdown_requested: Arc::new(AtomicBool::new(false)),
            command_handler: Mutex::new(None),
        })
    }

    /// 返回当前已记录的 P1 父进程 PID 与隔离命名空间前缀（供手势 SHM 环等直通消费端按需挂载）。
    pub fn parent_pid_and_namespace(&self) -> (u32, String) {
        self.parent_identity
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| (0, "Tools3000".to_string()))
    }

    pub fn is_shutdown_requested(&self) -> bool {
        self.shutdown_requested.load(Ordering::Acquire)
    }

    pub fn set_command_handler(&self, cb: OverlayCommandCallback) {
        *self.command_handler.lock().unwrap_or_else(|p| p.into_inner()) = Some(cb);
    }

    /// 连接三通道 IPC（控制管道 + `SharedInputCoherenceBlock` + `InputStreamRingView`）。
    pub fn connect_from_args(
        &self,
        args: &OverlayStartupArgs,
        on_shutdown: Arc<dyn Fn() + Send + Sync + 'static>,
    ) -> Result<bool, String> {
        // 1. 通道 2：只读挂载共享输入协调块与 1000Hz 输入流（允许在独立模式尚未建段时优雅跳过）
        let ns = args
            .namespace
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                std::env::var("TOOLS3000_RUNTIME_NS")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Tools3000".to_string())
            });
        if let Ok(mut id) = self.parent_identity.lock() {
            *id = (args.parent_pid, ns.clone());
        }
        if args.parent_pid != 0 {
            let coh = CoherenceBlockReader::open_for_parent(&ns, args.parent_pid);
            if coh.is_attached() {
                *self.coherence.lock().unwrap_or_else(|p| p.into_inner()) = Some(coh);
            }
            if let Ok(stream) = InputStreamConsumer::attach_for_parent(&ns, args.parent_pid, 1) {
                *self.input_stream.lock().unwrap_or_else(|p| p.into_inner()) = Some(stream);
            }
        }

        // 2. 通道 1：控制面命名管道连接
        let (Some(c2h), Some(h2c)) = (&args.c2h_pipe, &args.h2c_pipe) else {
            return Ok(false);
        };

        let pipe_args = tools3000_ipc_client::HostPipeArgs {
            c2h_pipe: c2h.clone(),
            h2c_pipe: h2c.clone(),
            parent_pid: args.parent_pid,
        };

        self.install_inbound_dispatchers();

        let shut_flag = Arc::clone(&self.shutdown_requested);
        let on_shut_cb = Arc::new(move || {
            shut_flag.store(true, Ordering::Release);
            on_shutdown();
        });

        let hello_payload = json!({
            "role": "overlay",
            "pid": std::process::id(),
            "appDir": args.app_dir,
            "namespace": ns,
            "supportsDComp": true,
            "supportsZeroDiskLedgerRestore": true,
        });

        let sess = start_duplex_pipe_session(pipe_args, hello_payload, on_shut_cb)?;
        *self.pipe_session.lock().unwrap_or_else(|p| p.into_inner()) = Some(sess);
        t3k_info!("P3 控制面管道已建连 (c2h={}, h2c={})", c2h, h2c);
        Ok(true)
    }

    fn install_inbound_dispatchers(&self) {
        let handler: tools3000_ipc_client::TargetHandlerFn = Arc::new(|env| {
            handle_inbound_envelope(&env);
        });
        for target in [
            "overlay",
            "capture",
            "pin",
            "scroll",
            "collage",
            "recording",
            "studio",
            "ocr",
            "toast",
            "keycast",
            "spotlight",
            "annotator",
            "gesture",
            "hotcorner",
            "dialog",
            "translate",
            "clipboard",
            "fileLocksmith",
            "quicklook",
            "windowManager",
            "quickSwitch",
            "snapZones",
            "focusBorder",
            "layoutHub",
            "workspaceHub",
            "theme",
            "capabilities",
            "i18n",
            "general",
            "ui",
            "host",
            "system",
            "perf",
        ] {
            register_target_handler(target, Arc::clone(&handler));
        }
    }

    /// 1ns 读取当前 P1 `InputContextBits`。
    #[inline]
    pub fn read_host_context_bits(&self) -> u64 {
        self.coherence
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(CoherenceBlockReader::read_host_context_bits)
            .unwrap_or(0)
    }

    /// 消费通道 2 1000Hz 输入流事件队列。
    pub fn drain_input_stream(&self, max_items: usize) -> Vec<InputStreamSlot> {
        self.input_stream
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|c| {
                if c.pending_len() == 0 {
                    Vec::new()
                } else {
                    c.drain_slots(max_items)
                }
            })
            .unwrap_or_default()
    }

    /// 委托 P1 -> P4 `Tools3000_Worker.exe` 执行隔离操作（如 `shell-dialog` / `shell-menu` / `ole-drag` / `ocr` / `inpaint` / `record-encode` / `studio-export`）。
    pub fn delegate_to_worker<F>(
        &self,
        worker_mode: &str,
        action: &str,
        params: Value,
        on_result: F,
    ) -> u64
    where
        F: FnOnce(Value) + Send + 'static,
    {
        let payload = serde_json::to_value(WorkerDelegationRequest {
            worker_mode: worker_mode.to_string(),
            action: action.to_string(),
            params,
        })
        .unwrap_or_else(|_| json!({}));
        call_rpc("host", "overlay.delegateWorker", payload, on_result)
    }

    pub fn has_pipe_session(&self) -> bool {
        self.pipe_session
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
    }

    /// 阻塞式请求 P1 主宿主 RPC 并等待 `rpc_resp` 回包（支持自定义 `timeout_ms`）。
    ///
    /// 防死锁铁律：严禁在 `t3k-ipc-reader` 读线程或持有任何 UI/注册表锁期间调用本方法。
    #[allow(dead_code)]
    pub fn call_host_rpc_sync(
        &self,
        target: &str,
        method: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        if std::thread::current().name() == Some("t3k-ipc-reader") {
            return Err(format!(
                "call_host_rpc_sync({target}.{method}) forbidden on t3k-ipc-reader thread"
            ));
        }
        let (tx, rx) = std::sync::mpsc::sync_channel::<Value>(1);
        let rpc_id = call_rpc(target, method, payload, move |val| {
            let _ = tx.send(val);
        });
        if rpc_id == 0 {
            let detail = rx
                .try_recv()
                .ok()
                .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_else(|| "no active outbound pipe".to_string());
            return Err(format!("host RPC send failed ({target}.{method}): {detail}"));
        }
        rx.recv_timeout(std::time::Duration::from_millis(timeout_ms.max(10)))
            .map_err(|e| format!("host RPC timeout ({target}.{method}, {timeout_ms}ms): {e}"))
    }

    /// 向 P1 推送事件通知（如贴图变更、窗口关闭归零状态等）。
    pub fn notify_host(&self, method: &str, payload: Value) -> bool {
        emit_event("overlay", method, payload)
    }

    /// 向 P1 回包或主动发信封。
    pub fn send_raw_envelope(&self, env: &HostEnvelope) -> bool {
        send_envelope(env)
    }

    pub fn stop(&self) {
        if let Some(sess) = self
            .pipe_session
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            sess.stop();
        }
        *self.coherence.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *self.input_stream.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

/// 同步便捷委托接口（供 OLE 拖出、AppsFolder 图标提取等同步/限时调用方使用；未连接管道时立即返回错误不阻塞）。
pub fn delegate_to_worker(action: &str, params: &Value) -> Result<Value, String> {
    let client = OverlayIpcClient::global();
    if !client.has_pipe_session() {
        return Err(format!("worker delegation skipped ({action}): no active pipe session"));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    client.delegate_to_worker("worker", action, params.clone(), move |val| {
        let _ = tx.send(val);
    });
    rx.recv_timeout(std::time::Duration::from_millis(2000))
        .map_err(|e| format!("worker delegation timeout ({action}): {e}"))
}

/// 统一处理来自 P1 的下行命令与主题/能力/账本广播。
pub fn handle_inbound_envelope(env: &HostEnvelope) {
    match env.method.as_str() {
        "theme:snapshotChanged" => {
            OverlayThemeHub::global().apply_theme_snapshot_json(&env.payload);
            crate::ipc_dispatch::push_ui_command(
                crate::ipc_dispatch::OverlayUiCommand::HotZoneThemeRefresh,
            );
            crate::ui_native::refresh_theme_for_open_windows();
        }
        "capabilities:changed" => {
            OverlayThemeHub::global().apply_capabilities_json(&env.payload);
            crate::ui_native::refresh_theme_for_open_windows();
        }
        "system:resourceProfile" | "system.resourceProfile" => {
            if let Some(snap) = apply_resource_profile_payload(&env.payload) {
                t3k_info!(
                    "P3 applied system:resourceProfile tier={} overlay_idle_release_ms={} hdd_guard={}",
                    snap.hardware.memory_tier().as_str(),
                    snap.budgets.overlay_compositor_idle_release_ms,
                    snap.budgets.hdd_pagefile_guard_active
                );
                crate::ipc_dispatch::wake_main_ui_thread();
            }
        }
        "perf:trimMemoryRequested" | "perf.trimMemoryRequested" | "trimMemory" => {
            trigger_trim_memory_requested();
        }
        "overlay.restoreLedger" => {
            if let Err(err) = crate::ledger_restore::restore_ledger_from_payload(&env.payload) {
                t3k_warn!("执行 overlay.restoreLedger 失败: {err}");
            }
        }
        _ => {}
    }

    let cb_opt = OverlayIpcClient::global()
        .command_handler
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    if let Some(cb) = cb_opt {
        cb(env);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use t3k_ipc::{FRAME_SHM_MAGIC, InputStreamEventKind, pin_shm_name};

    #[test]
    fn parses_overlay_startup_flags_and_handles_theme_snapshot_dispatch() {
        let args = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--pipe",
            r"\\.\pipe\Tools3000RustDev_overlay_s1_u123_1",
            "--parent-pid",
            "4321",
            "--app-dir",
            r"C:\Tools3000\bin",
            "--namespace",
            "Tools3000RustDev",
            "--probe-window",
            "toast",
            "--headless-smoke",
        ]);
        assert_eq!(
            args.c2h_pipe.as_deref(),
            Some(r"\\.\pipe\Tools3000RustDev_overlay_s1_u123_1_c2h")
        );
        assert_eq!(
            args.h2c_pipe.as_deref(),
            Some(r"\\.\pipe\Tools3000RustDev_overlay_s1_u123_1_h2c")
        );
        assert_eq!(args.parent_pid, 4321);
        assert_eq!(args.probe_window.as_deref(), Some("toast"));
        assert!(args.headless_smoke);
        assert_eq!(args.snapshot_phase2, None);

        let snap_args = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--snapshot-phase2",
            r"C:\tmp\phase2_check",
        ]);
        assert_eq!(
            snap_args.snapshot_phase2.as_deref(),
            Some(r"C:\tmp\phase2_check")
        );

        let snap_eq_args = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--namespace=Tools3000OverlayIso",
            "--snapshot-phase2=C:\\tmp\\eq_check",
        ]);
        assert_eq!(
            snap_eq_args.namespace.as_deref(),
            Some("Tools3000OverlayIso")
        );
        assert_eq!(
            snap_eq_args.snapshot_phase2.as_deref(),
            Some(r"C:\tmp\eq_check")
        );

        let snap4_default = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--snapshot-phase4",
        ]);
        assert_eq!(
            snap4_default.snapshot_phase4.as_deref(),
            Some(r".sandbox\phase4_visual_check")
        );
        let snap4_dir = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--snapshot-phase4",
            r"C:\tmp\phase4_check",
        ]);
        assert_eq!(
            snap4_dir.snapshot_phase4.as_deref(),
            Some(r"C:\tmp\phase4_check")
        );
        let snap4_eq = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--snapshot-phase4=C:\\tmp\\eq4_check",
        ]);
        assert_eq!(
            snap4_eq.snapshot_phase4.as_deref(),
            Some(r"C:\tmp\eq4_check")
        );
        let lock_args = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--file-locksmith",
            r"C:\Work\locked.dll",
        ]);
        assert_eq!(
            lock_args.file_locksmith_path.as_deref(),
            Some(r"C:\Work\locked.dll")
        );
        let lock_eq = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--file-locksmith=C:\\Work\\b.txt",
        ]);
        assert_eq!(
            lock_eq.file_locksmith_path.as_deref(),
            Some(r"C:\Work\b.txt")
        );

        // 校验下行事件分发可触发命令回调与主题快照同步
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_cb = Arc::clone(&hits);
        OverlayIpcClient::global().set_command_handler(Arc::new(move |env| {
            if env.method == "toast.show" {
                hits_cb.fetch_add(1, Ordering::AcqRel);
            }
        }));
        handle_inbound_envelope(&HostEnvelope {
            kind: "cmd".to_string(),
            id: 0,
            target: "toast".to_string(),
            method: "toast.show".to_string(),
            payload: json!({"text": "ok"}),
            trace_id: None,
        });
        assert_eq!(hits.load(Ordering::Acquire), 1);
    }

    #[test]
    fn channel2_coherence_and_input_stream_and_channel3_ro_bgra_shm_work_end_to_end() {
        let pid = std::process::id();
        let ns = format!("T3kOverlayIpc_{pid}");

        // 1. 通道 2a：SharedInputCoherenceBlock 1ns 原子读
        let coh_name = format!(r"Local\{ns}_InputCoherence_{pid}");
        let mut coh_host = SharedMemoryMapping::create_named_rw_exclusive(
            &coh_name,
            size_of::<SharedInputCoherenceBlock>(),
        )
        .unwrap();
        unsafe {
            let blk = &mut *(coh_host.as_mut_ptr().unwrap() as *mut SharedInputCoherenceBlock);
            *blk = SharedInputCoherenceBlock::new_initialized();
            blk.host_context_bits.store(0b1101_0001, Ordering::Release);
            blk.host_flags.store(0x2A, Ordering::Release);
        }
        let reader = CoherenceBlockReader::open_for_parent(&ns, pid);
        assert!(reader.is_attached());
        assert_eq!(reader.read_host_context_bits(), 0b1101_0001);
        assert_eq!(reader.read_host_flags(), 0x2A);

        // 2. 通道 2b：InputStreamRingView 消费 1000Hz 事件
        let ring_name = input_stream_shm_name(&ns, pid, 1);
        let total = input_stream_shm_total_bytes(DEFAULT_INPUT_STREAM_CAPACITY);
        let mut ring_host =
            SharedMemoryMapping::create_named_rw_exclusive(&ring_name, total).unwrap();
        let producer = unsafe {
            InputStreamRingView::init_in_buffer(
                NonNull::new(ring_host.as_mut_ptr().unwrap()).unwrap(),
                DEFAULT_INPUT_STREAM_CAPACITY as u32,
            )
            .unwrap()
        };
        assert!(producer.try_push(InputStreamSlot {
            seq: 1,
            event_kind: InputStreamEventKind::MouseMove as u32,
            vk_or_button: 0,
            x: -320,
            y: 480,
            delta: 0,
            timestamp_ms: 100,
        }));
        let consumer = InputStreamConsumer::attach_for_parent(&ns, pid, 1).unwrap();
        let items = consumer.drain_slots(8);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].x, -320);
        assert_eq!(items[0].y, 480);

        // 3. 通道 3：FILE_MAP_READ 只读映射 BGRA 贴图 SHM（两阶段读头 + 像素）
        let pin_name = pin_shm_name(&ns, pid, 88);
        let bytes = size_of::<FrameShmHeader>() + 4 * 2 * 4;
        let mut p1_pin = SharedMemoryMapping::create_named_rw_exclusive(&pin_name, bytes).unwrap();
        unsafe {
            let hdr = &mut *(p1_pin.as_mut_ptr().unwrap() as *mut FrameShmHeader);
            hdr.init_bgra(4, 2, 16, 144, 144, 0xCAFE_BABE);
            assert_eq!(hdr.magic.load(Ordering::Acquire), FRAME_SHM_MAGIC);
            let px = p1_pin.as_mut_ptr().unwrap().add(size_of::<FrameShmHeader>());
            std::ptr::copy_nonoverlapping([9u8, 88, 177, 255].as_ptr(), px, 4);
        }
        let mapped = read_bgra_frame_from_shm(&pin_name).unwrap();
        assert_eq!(mapped.width, 4);
        assert_eq!(mapped.height, 2);
        assert_eq!(mapped.dpi_x, 144);
        assert_eq!(mapped.color_profile_crc, 0xCAFE_BABE);
        assert_eq!(&mapped.image.row(0)[0..4], &[9, 88, 177, 255]);
    }

    #[test]
    fn call_host_rpc_sync_roundtrips_and_blocks_ipc_reader_thread() {
        use tools3000_ipc_client::{dispatch_inbound_envelope, set_outbound_sender};

        // 1. 禁止在 t3k-ipc-reader 线程调用以防死锁
        let h = std::thread::Builder::new()
            .name("t3k-ipc-reader".to_string())
            .spawn(|| {
                OverlayIpcClient::global().call_host_rpc_sync("host", "overlay.translateBatch", json!({}), 100)
            })
            .unwrap();
        let reader_err = h.join().unwrap().unwrap_err();
        assert!(reader_err.contains("t3k-ipc-reader"));

        // 2. 注入模拟发送器：收到 rpc 后异步回发匹配 id 的 rpc_resp
        set_outbound_sender(Some(Arc::new(|raw| {
            if let Ok(env) = serde_json::from_str::<HostEnvelope>(raw)
                && env.kind == "rpc"
                && env.method == "overlay.translateBatch"
            {
                std::thread::spawn(move || {
                    dispatch_inbound_envelope(HostEnvelope {
                        kind: "rpc_resp".to_string(),
                        id: env.id,
                        target: env.target,
                        method: env.method,
                        payload: json!({ "ok": true, "translations": ["你好"] }),
                        trace_id: env.trace_id,
                    });
                });
            }
        })));

        let resp = OverlayIpcClient::global()
            .call_host_rpc_sync(
                "host",
                "overlay.translateBatch",
                json!({ "texts": ["hello"], "targetLang": "zh-CN" }),
                1000,
            )
            .unwrap();
        set_outbound_sender(None);
        assert_eq!(resp["ok"], json!(true));
        assert_eq!(resp["translations"], json!(["你好"]));
    }

    #[test]
    fn parse_snapshot_phase3_cli_flags_works() {
        let a = parse_overlay_startup_args(["Tools3000_Overlay.exe", "--snapshot-phase3"]);
        assert_eq!(a.snapshot_phase3.as_deref(), Some(r".sandbox\phase3_visual_check"));

        let b = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--snapshot-phase3",
            "--headless-smoke",
        ]);
        assert_eq!(b.snapshot_phase3.as_deref(), Some(r".sandbox\phase3_visual_check"));
        assert!(b.headless_smoke);

        let c = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--snapshot-phase3",
            r"D:\out\p3",
        ]);
        assert_eq!(c.snapshot_phase3.as_deref(), Some(r"D:\out\p3"));

        let d = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            r"--snapshot-phase3=D:\out\p3_eq",
        ]);
        assert_eq!(d.snapshot_phase3.as_deref(), Some(r"D:\out\p3_eq"));

        let fl1 = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--file-locksmith",
            r"C:\Temp\a.txt",
        ]);
        assert_eq!(fl1.file_locksmith_path.as_deref(), Some(r"C:\Temp\a.txt"));

        let fl2 = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            "--locksmith",
            r"C:\Temp\b.txt",
        ]);
        assert_eq!(fl2.file_locksmith_path.as_deref(), Some(r"C:\Temp\b.txt"));

        let fl3 = parse_overlay_startup_args([
            "Tools3000_Overlay.exe",
            r"--locksmith=C:\Temp\c.txt",
        ]);
        assert_eq!(fl3.file_locksmith_path.as_deref(), Some(r"C:\Temp\c.txt"));
    }

    #[test]
    fn resource_profile_and_trim_memory_events_update_p3_governance_state() {
        use std::sync::atomic::AtomicUsize;
        use t3k_system::resource_profile::MemoryTier;

        let hook_hits = Arc::new(AtomicUsize::new(0));
        let hook_hits_clone = Arc::clone(&hook_hits);
        register_trim_memory_hook(Arc::new(move || {
            hook_hits_clone.fetch_add(1, Ordering::Relaxed);
        }));

        let _ = take_trim_memory_requested();
        handle_inbound_envelope(&HostEnvelope {
            id: 101,
            kind: "event".into(),
            target: "system".into(),
            method: "system:resourceProfile".into(),
            payload: json!({
                "hardware": {
                    "memoryTier": "high_capacity",
                    "totalMemoryGB": 32.0,
                    "storageType": "hdd",
                    "appDataOnHdd": true,
                    "gpuClass": "discrete",
                    "dedicatedVramMB": 8192
                },
                "budgets": {
                    "overlayCompositorIdleReleaseMs": 45000,
                    "overlayCompositorIdleReleaseSec": 45,
                    "hddPagefileGuardActive": true,
                    "gpuiMemoryPolicy": "warm_standby",
                    "inpaintUseDirectMlGpu": true,
                    "inpaintMaxInferSide": 1024
                }
            }),
            trace_id: None,
        });
        let snap = current_resource_profile_snapshot();
        assert_eq!(snap.hardware.memory_tier(), MemoryTier::HighCapacity);
        assert_eq!(overlay_compositor_idle_release_ms(), 45_000);
        assert!(is_system_drive_rotational());

        handle_inbound_envelope(&HostEnvelope {
            id: 102,
            kind: "event".into(),
            target: "perf".into(),
            method: "perf:trimMemoryRequested".into(),
            payload: json!({ "source": "settings" }),
            trace_id: None,
        });
        assert!(take_trim_memory_requested());
        assert!(!take_trim_memory_requested());
        assert!(hook_hits.load(Ordering::Relaxed) >= 1);
    }
}
