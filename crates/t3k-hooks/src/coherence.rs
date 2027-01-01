//! 双进程 (`Tools3000.exe` <-> `Tools3000_WindowKit.exe`) 64 字节无锁共享输入协调区 (SSOT)。
//!
//! 严格保证二进制布局与 `src/window_kit/src/core/input_coherence.rs` 及 C++
//! `SharedInputCoherenceBlock` 100% 字节级一致（64 字节大小、64 字节对齐、字段偏移精确对齐），
//! 原生支持 x64 与 ARM64 架构。

use std::ffi::OsStr;
use std::mem::{align_of, offset_of, size_of};
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;
use std::sync::Mutex;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::core::PCWSTR;

use crate::constants::{
    COHERENCE_FLAG_HOST_CAPTURE_ACTIVE, COHERENCE_FLAG_QUICK_SWITCH_ACTIVE,
    COHERENCE_FLAG_QUICK_SWITCH_SEARCH_LOCKED, COHERENCE_MAGIC, COHERENCE_VERSION,
};

/// 严格 64 字节对齐的跨进程共享输入协调块。
#[repr(C, align(64))]
pub struct SharedInputCoherenceBlock {
    /// offset 0: 魔数 `0x5433_4943` ("T3IC")。
    pub magic: AtomicU32,
    /// offset 4: 协议版本号 (`1`)。
    pub version: AtomicU32,
    /// offset 8: WindowKit 单写标志位（QuickSwitch 状态）。
    pub flags: AtomicU32,
    /// offset 12: 宿主 Tools3000 单写标志位（截屏覆盖层活跃状态，与 `flags` 物理分离零 RMW 竞争）。
    pub host_flags: AtomicU32,
    /// offset 16: 每次 WindowKit 消费 `Alt+*` 组合键即递增，同步熔断宿主 `Double+Alt` 误触。
    pub alt_combo_seq: AtomicU64,
    /// offset 24: P1 原子写入的 `InputContextBits` 低 64 位镜像（供 P3 1ns 原子只读）。
    pub host_context_bits: AtomicU64,
    /// offset 32..63: 缓存行填充至 64 字节。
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
    /// 构造一个已初始化魔数与版本号的本地块（用于单测与内存共享初始化）。
    pub const fn new_initialized() -> Self {
        Self {
            magic: AtomicU32::new(COHERENCE_MAGIC),
            version: AtomicU32::new(COHERENCE_VERSION),
            flags: AtomicU32::new(0),
            host_flags: AtomicU32::new(0),
            alt_combo_seq: AtomicU64::new(0),
            host_context_bits: AtomicU64::new(0),
            padding: [0u8; 32],
        }
    }
}

/// 生成指定宿主 PID 对应的会话内局部文件映射名。
pub fn mapping_name_for_host_pid(host_pid: u32) -> String {
    format!(r"Local\Tools3000_InputCoherence_{host_pid}")
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

struct MappingOwner {
    handle: isize,
    view: isize,
    is_host_owner: bool,
}

/// 双进程 64 字节无锁共享输入协调区管理器（支持宿主创建、客户端打开与离线外部块测试注入）。
pub struct SharedInputCoherence {
    lifecycle: Mutex<Option<MappingOwner>>,
    active_block: AtomicPtr<SharedInputCoherenceBlock>,
    test_override: AtomicPtr<SharedInputCoherenceBlock>,
}

// 仅通过底层 Win32 映射句柄与原子指针访问 64B 对齐原子块，可安全跨线程共享。
unsafe impl Send for SharedInputCoherence {}
unsafe impl Sync for SharedInputCoherence {}

impl Default for SharedInputCoherence {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedInputCoherence {
    pub const fn new() -> Self {
        Self {
            lifecycle: Mutex::new(None),
            active_block: AtomicPtr::new(null_mut()),
            test_override: AtomicPtr::new(null_mut()),
        }
    }

    /// 宿主端创建（或幂等复用）当前进程 PID 对应的 64 字节共享内存块。
    pub fn ensure_host_created(&self) -> bool {
        let pid = unsafe { GetCurrentProcessId() };
        self.ensure_host_created_for_name(&mapping_name_for_host_pid(pid))
    }

    /// 宿主端按显式映射名创建 64 字节共享内存块（便于同进程内隔离集成测试）。
    pub fn ensure_host_created_for_name(&self, mapping_name: &str) -> bool {
        if !self.active_block.load(Ordering::Acquire).is_null() {
            return true;
        }
        let mut guard = match self.lifecycle.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if guard.is_some() {
            return !self.active_block.load(Ordering::Acquire).is_null();
        }

        let wide = to_wide_null(mapping_name);
        unsafe {
            let Ok(hmap) = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                size_of::<SharedInputCoherenceBlock>() as u32,
                PCWSTR(wide.as_ptr()),
            ) else {
                t3k_logging::t3k_warn!(
                    "[InputCoherence] CreateFileMappingW failed for name={mapping_name}"
                );
                return false;
            };
            if hmap.is_invalid() {
                return false;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(hmap);
                t3k_logging::t3k_warn!(
                    "[InputCoherence] CreateFileMappingW rejected existing mapping (ERROR_ALREADY_EXISTS) for name={mapping_name}"
                );
                return false;
            }
            let view = MapViewOfFile(
                hmap,
                FILE_MAP_ALL_ACCESS,
                0,
                0,
                size_of::<SharedInputCoherenceBlock>(),
            );
            if view.Value.is_null() {
                let _ = CloseHandle(hmap);
                return false;
            }

            std::ptr::write_bytes(view.Value as *mut u8, 0, size_of::<SharedInputCoherenceBlock>());
            let blk = view.Value as *mut SharedInputCoherenceBlock;
            (*blk).version.store(COHERENCE_VERSION, Ordering::Relaxed);
            (*blk).flags.store(0, Ordering::Relaxed);
            (*blk).host_flags.store(0, Ordering::Relaxed);
            (*blk).alt_combo_seq.store(0, Ordering::Relaxed);
            (*blk).host_context_bits.store(0, Ordering::Relaxed);
            (*blk).magic.store(COHERENCE_MAGIC, Ordering::Release);

            self.active_block.store(blk, Ordering::Release);
            *guard = Some(MappingOwner {
                handle: hmap.0 as isize,
                view: view.Value as isize,
                is_host_owner: true,
            });
            true
        }
    }

    /// 客户端打开既有共享内存映射（按宿主 PID）。
    pub fn open_for_host_pid(&self, host_pid: u32) -> bool {
        if host_pid == 0 {
            return false;
        }
        self.open_for_name(&mapping_name_for_host_pid(host_pid))
    }

    /// 客户端按映射名打开并校验魔数与版本号。
    pub fn open_for_name(&self, mapping_name: &str) -> bool {
        let mut guard = match self.lifecycle.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if guard.is_some() {
            return !self.active_block.load(Ordering::Acquire).is_null();
        }
        let wide = to_wide_null(mapping_name);
        unsafe {
            let Ok(hmap) = OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(wide.as_ptr()))
            else {
                return false;
            };
            if hmap.is_invalid() {
                return false;
            }
            let view = MapViewOfFile(
                hmap,
                FILE_MAP_ALL_ACCESS,
                0,
                0,
                size_of::<SharedInputCoherenceBlock>(),
            );
            if view.Value.is_null() {
                let _ = CloseHandle(hmap);
                return false;
            }
            let blk = view.Value as *mut SharedInputCoherenceBlock;
            let magic = (*blk).magic.load(Ordering::Acquire);
            let version = (*blk).version.load(Ordering::Acquire);
            if magic != COHERENCE_MAGIC || version != COHERENCE_VERSION {
                let _ = UnmapViewOfFile(view);
                let _ = CloseHandle(hmap);
                return false;
            }
            self.active_block.store(blk, Ordering::Release);
            *guard = Some(MappingOwner {
                handle: hmap.0 as isize,
                view: view.Value as isize,
                is_host_owner: false,
            });
            true
        }
    }

    /// 安全清零并解除共享内存映射。
    pub fn shutdown(&self) {
        let mut guard = match self.lifecycle.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let ptr = self.active_block.swap(null_mut(), Ordering::AcqRel);
        if let Some(owner) = guard.take() {
            unsafe {
                if !ptr.is_null() {
                    if owner.is_host_owner {
                        (*ptr).flags.store(0, Ordering::Release);
                        (*ptr).host_flags.store(0, Ordering::Release);
                    } else {
                        (*ptr).flags.store(0, Ordering::Release);
                    }
                }
                if owner.view != 0 {
                    let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                        Value: owner.view as *mut core::ffi::c_void,
                    });
                }
                if owner.handle != 0 {
                    let _ = CloseHandle(HANDLE(owner.handle as *mut core::ffi::c_void));
                }
            }
        }
    }

    /// 绑定外部内存块（用于离线单元测试；传入空指针撤销覆写）。
    ///
    /// # Safety
    /// 调用方须确保在撤销覆写前 `block` 指向合法且存活的 `SharedInputCoherenceBlock`。
    pub unsafe fn bind_external_block_for_testing(&self, block: *mut SharedInputCoherenceBlock) {
        self.test_override.store(block, Ordering::Release);
    }

    #[inline]
    fn current_valid_block(&self) -> Option<&SharedInputCoherenceBlock> {
        let override_ptr = self.test_override.load(Ordering::Acquire);
        let ptr = if !override_ptr.is_null() {
            override_ptr
        } else {
            self.active_block.load(Ordering::Acquire)
        };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: 映射在 `shutdown()` 置空前保持有效，或测试覆写块由调用方保证生命周期。
        let blk = unsafe { &*ptr };
        if blk.magic.load(Ordering::Acquire) != COHERENCE_MAGIC {
            return None;
        }
        Some(blk)
    }

    #[inline]
    pub fn is_quick_switch_active(&self) -> bool {
        self.current_valid_block()
            .is_some_and(|b| (b.flags.load(Ordering::Acquire) & COHERENCE_FLAG_QUICK_SWITCH_ACTIVE) != 0)
    }

    #[inline]
    pub fn is_quick_switch_search_locked(&self) -> bool {
        self.current_valid_block().is_some_and(|b| {
            (b.flags.load(Ordering::Acquire) & COHERENCE_FLAG_QUICK_SWITCH_SEARCH_LOCKED) != 0
        })
    }

    #[inline]
    pub fn is_capture_active(&self) -> bool {
        self.current_valid_block().is_some_and(|b| {
            (b.host_flags.load(Ordering::Acquire) & COHERENCE_FLAG_HOST_CAPTURE_ACTIVE) != 0
        })
    }

    #[inline]
    pub fn alt_combo_seq(&self) -> u64 {
        self.current_valid_block()
            .map_or(0, |b| b.alt_combo_seq.load(Ordering::Acquire))
    }

    #[inline]
    pub fn poll_alt_combo_changed(&self, last_seen_seq: &mut u64) -> bool {
        let cur = self.alt_combo_seq();
        if cur != *last_seen_seq {
            *last_seen_seq = cur;
            true
        } else {
            false
        }
    }

    #[inline]
    pub fn set_quick_switch_flags(&self, active: bool, search_locked: bool) {
        if let Some(blk) = self.current_valid_block() {
            let mut next = 0u32;
            if active {
                next |= COHERENCE_FLAG_QUICK_SWITCH_ACTIVE;
                if search_locked {
                    next |= COHERENCE_FLAG_QUICK_SWITCH_SEARCH_LOCKED;
                }
            }
            blk.flags.store(next, Ordering::Release);
        }
    }

    #[inline]
    pub fn clear_quick_switch_flags(&self) {
        self.set_quick_switch_flags(false, false);
    }

    #[inline]
    pub fn set_capture_active(&self, active: bool) {
        if let Some(blk) = self.current_valid_block() {
            if active {
                blk.host_flags
                    .fetch_or(COHERENCE_FLAG_HOST_CAPTURE_ACTIVE, Ordering::Release);
            } else {
                blk.host_flags
                    .fetch_and(!COHERENCE_FLAG_HOST_CAPTURE_ACTIVE, Ordering::Release);
            }
        }
    }

    #[inline]
    pub fn notify_alt_combo_consumed(&self) {
        if let Some(blk) = self.current_valid_block() {
            blk.alt_combo_seq.fetch_add(1, Ordering::Release);
        }
    }

    #[inline]
    pub fn write_host_context_bits(&self, bits: u64) {
        if let Some(blk) = self.current_valid_block() {
            blk.host_context_bits.store(bits, Ordering::Release);
        }
    }

    #[inline]
    pub fn host_context_bits(&self) -> u64 {
        self.current_valid_block()
            .map_or(0, |b| b.host_context_bits.load(Ordering::Acquire))
    }
}

impl Drop for SharedInputCoherence {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_layout_matches_windowkit_and_cpp_exact_offsets() {
        assert_eq!(size_of::<SharedInputCoherenceBlock>(), 64);
        assert_eq!(align_of::<SharedInputCoherenceBlock>(), 64);
        assert_eq!(offset_of!(SharedInputCoherenceBlock, magic), 0);
        assert_eq!(offset_of!(SharedInputCoherenceBlock, version), 4);
        assert_eq!(offset_of!(SharedInputCoherenceBlock, flags), 8);
        assert_eq!(offset_of!(SharedInputCoherenceBlock, host_flags), 12);
        assert_eq!(offset_of!(SharedInputCoherenceBlock, alt_combo_seq), 16);
        assert_eq!(offset_of!(SharedInputCoherenceBlock, host_context_bits), 24);
        assert_eq!(
            mapping_name_for_host_pid(12345),
            r"Local\Tools3000_InputCoherence_12345"
        );
    }

    #[test]
    fn real_win32_file_mapping_host_and_client_coherence_roundtrip() {
        let pid = unsafe { GetCurrentProcessId() };
        let name = format!(r"Local\Tools3000_InputCoherence_UT_{pid}_roundtrip");
        let host = SharedInputCoherence::new();
        let client = SharedInputCoherence::new();

        assert!(host.ensure_host_created_for_name(&name));
        assert!(client.open_for_name(&name));

        // 宿主写 host_flags，客户端写 flags & alt_combo_seq，物理分离零竞争
        host.set_capture_active(true);
        assert!(client.is_capture_active());
        assert!(!host.is_quick_switch_active());

        client.set_quick_switch_flags(true, true);
        assert!(host.is_quick_switch_active());
        assert!(host.is_quick_switch_search_locked());
        assert!(client.is_capture_active());

        let mut last_seq = 0u64;
        assert!(!host.poll_alt_combo_changed(&mut last_seq));
        client.notify_alt_combo_consumed();
        assert!(host.poll_alt_combo_changed(&mut last_seq));
        assert_eq!(last_seq, 1);

        client.shutdown();
        host.shutdown();
    }

    #[test]
    fn ensure_host_created_for_name_rejects_already_existing_mapping_fail_closed() {
        let pid = unsafe { GetCurrentProcessId() };
        let name = format!(r"Local\Tools3000_InputCoherence_UT_{pid}_squat_guard");
        let host1 = SharedInputCoherence::new();
        let host2 = SharedInputCoherence::new();

        assert!(host1.ensure_host_created_for_name(&name));
        host1.set_capture_active(true);

        // 同名共享内存已存在时，CreateFileMappingW 命中 ERROR_ALREADY_EXISTS 必须闭环拒收并关闭句柄，
        // 绝不可覆盖或清零既有宿主映射。
        assert!(!host2.ensure_host_created_for_name(&name));
        assert!(host1.is_capture_active());

        host1.shutdown();
        assert!(host2.ensure_host_created_for_name(&name));
        host2.shutdown();
    }

    #[test]
    fn open_for_name_ignores_stale_error_already_exists_while_host_create_fails_closed() {
        use windows::Win32::Foundation::SetLastError;

        let pid = unsafe { GetCurrentProcessId() };
        let name = format!(r"Local\Tools3000_InputCoherence_UT_{pid}_stale_last_error");
        let host = SharedInputCoherence::new();
        let squatter = SharedInputCoherence::new();
        let client = SharedInputCoherence::new();

        assert!(host.ensure_host_created_for_name(&name));
        // 宿主机已创建同名映射，二次 ensure_host_created_for_name 必须因 ERROR_ALREADY_EXISTS 闭环拒收
        assert!(!squatter.ensure_host_created_for_name(&name));

        // 即使同线程先前 Win32 调用遗留了 LastError = ERROR_ALREADY_EXISTS，客户端 open_for_name 仍须成功打开
        unsafe {
            SetLastError(ERROR_ALREADY_EXISTS);
        }
        assert!(client.open_for_name(&name));

        client.shutdown();
        host.shutdown();
    }
}
