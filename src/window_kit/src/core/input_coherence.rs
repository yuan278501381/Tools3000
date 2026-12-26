// ─────────────────────────────────────────────────────────────────────────────
// core/input_coherence.rs — 双进程 (Tools3000.exe <-> Tools3000_WindowKit.exe)
//                           64 字节无锁共享输入协调区客户端 (与 C++ 1:1 二进制对齐)
//
// 职责:
//   1. 1000Hz 低级钩子热路径仅执行 1 条用户态原子指令 (~3-5ns, 0 系统调用, 0 锁):
//      - notify_alt_combo_consumed(): 消费 Alt+Tab / Alt+` / Alt+Space / Alt+1..9 /
//        Alt+Drag / Alt+Wheel 瞬间原子递增序列号，数学级根治宿主 Double+Alt 误触；
//      - set_quick_switch_flags(): 同步 QuickSwitch 活跃态（含 120ms 延迟显窗期），
//        彻底免疫双 WH_KEYBOARD_LL 钩子安装先后顺序，防止 Alt+Space 搜索/QuickLook/
//        无焦点剪贴板在切窗期间抢键。
//   2. 脱离主进程独立运行（CLI / 单测 / 隔离运行）时静默降级为无操作，零报错零开销。
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::win_utils::to_wide;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS,
};

pub const COHERENCE_MAGIC: u32 = 0x5433_4943; // "T3IC"
pub const COHERENCE_VERSION: u32 = 1;

pub const COHERENCE_FLAG_QUICK_SWITCH_ACTIVE: u32 = 1 << 0;
pub const COHERENCE_FLAG_QUICK_SWITCH_SEARCH_LOCKED: u32 = 1 << 1;

/// 宿主 Tools3000.exe 单写标志位 (offset 12 `host_flags`，与 WindowKit 单写 `flags` 物理分离，0 RMW 竞争)
pub const COHERENCE_FLAG_HOST_CAPTURE_ACTIVE: u32 = 1 << 0;

#[repr(C, align(64))]
pub struct SharedInputCoherenceBlock {
    pub magic: AtomicU32,         // offset 0
    pub version: AtomicU32,       // offset 4
    pub flags: AtomicU32,         // offset 8  (WindowKit 单写)
    pub host_flags: AtomicU32,    // offset 12 (宿主 Tools3000 单写)
    pub alt_combo_seq: AtomicU64, // offset 16
    pub reserved1: AtomicU64,     // offset 24
    pub padding: [u8; 32],        // offset 32..63
}

struct MappingOwner {
    handle: isize,
    view: isize,
}

static COHERENCE_PTR: AtomicPtr<SharedInputCoherenceBlock> = AtomicPtr::new(std::ptr::null_mut());
static MAPPING_OWNER: Mutex<Option<MappingOwner>> = Mutex::new(None);

pub fn mapping_name_for_host_pid(host_pid: u32) -> String {
    format!("Local\\Tools3000_InputCoherence_{host_pid}")
}

/// 连接宿主 Tools3000.exe 创建的 64B 共享输入协调区（独立运行找不到映射时静默降级）
pub fn init_for_parent_pid(parent_pid: Option<u32>) -> bool {
    let Some(pid) = parent_pid else {
        return false;
    };
    if pid == 0 {
        return false;
    }

    let Ok(mut guard) = MAPPING_OWNER.lock() else {
        return false;
    };
    if guard.is_some() {
        return true;
    }

    let wide = to_wide(&mapping_name_for_host_pid(pid));
    unsafe {
        let Ok(hmap) = OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(wide.as_ptr())) else {
            return false;
        };
        if hmap.is_invalid() {
            return false;
        }
        let view = MapViewOfFile(hmap, FILE_MAP_ALL_ACCESS, 0, 0, size_of::<SharedInputCoherenceBlock>());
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

        COHERENCE_PTR.store(blk, Ordering::Release);
        *guard = Some(MappingOwner {
            handle: hmap.0 as isize,
            view: view.Value as isize,
        });
        true
    }
}

/// 优雅退出时清零共享标志并安全解除映射
pub fn shutdown() {
    set_quick_switch_flags(false, false);
    COHERENCE_PTR.store(std::ptr::null_mut(), Ordering::Release);
    if let Ok(mut guard) = MAPPING_OWNER.lock() {
        if let Some(owner) = guard.take() {
            unsafe {
                if owner.view != 0 {
                    let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                        Value: owner.view as *mut c_void,
                    });
                }
                if owner.handle != 0 {
                    let _ = CloseHandle(HANDLE(owner.handle as *mut c_void));
                }
            }
        }
    }
}

/// 1000Hz 钩子热路径原子递增 Alt 组合消费序列号（~3ns，同步熔断宿主 Double+Alt 双击状态机）
#[inline]
pub fn notify_alt_combo_consumed() {
    let ptr = COHERENCE_PTR.load(Ordering::Acquire);
    if !ptr.is_null() {
        unsafe {
            (*ptr).alt_combo_seq.fetch_add(1, Ordering::Release);
        }
    }
}

/// 同步 QuickSwitch 活跃态与搜索锁定态至共享协调区（供宿主礼让 Alt+Space / Space / 剪贴板导航）
#[inline]
pub fn set_quick_switch_flags(active: bool, search_locked: bool) {
    let ptr = COHERENCE_PTR.load(Ordering::Acquire);
    if !ptr.is_null() {
        let mut bits = 0u32;
        if active {
            bits |= COHERENCE_FLAG_QUICK_SWITCH_ACTIVE;
            if search_locked {
                bits |= COHERENCE_FLAG_QUICK_SWITCH_SEARCH_LOCKED;
            }
        }
        unsafe {
            (*ptr).flags.store(bits, Ordering::Release);
        }
    }
}

/// 1000Hz 钩子热路径读取宿主截屏覆盖层活跃标志（含冻屏窗口期，~3ns 原子读取，防 Alt+Drag 抢鼠，#580）
#[inline]
pub fn is_capture_active() -> bool {
    let ptr = COHERENCE_PTR.load(Ordering::Acquire);
    if ptr.is_null() {
        return false;
    }
    unsafe {
        ((*ptr).host_flags.load(Ordering::Acquire) & COHERENCE_FLAG_HOST_CAPTURE_ACTIVE) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of};

    #[test]
    fn shared_input_coherence_block_matches_cpp_binary_layout() {
        assert_eq!(size_of::<SharedInputCoherenceBlock>(), 64);
        assert_eq!(align_of::<SharedInputCoherenceBlock>(), 64);
        assert_eq!(offset_of!(SharedInputCoherenceBlock, magic), 0);
        assert_eq!(offset_of!(SharedInputCoherenceBlock, version), 4);
        assert_eq!(offset_of!(SharedInputCoherenceBlock, flags), 8);
        assert_eq!(offset_of!(SharedInputCoherenceBlock, host_flags), 12);
        assert_eq!(offset_of!(SharedInputCoherenceBlock, alt_combo_seq), 16);
        assert_eq!(
            mapping_name_for_host_pid(12345),
            "Local\\Tools3000_InputCoherence_12345"
        );
    }

    #[test]
    fn coherence_atomics_work_without_mapping_and_with_bound_block() {
        // 未映射时安全降级不崩溃
        notify_alt_combo_consumed();
        set_quick_switch_flags(true, false);
        set_quick_switch_flags(false, false);
        assert!(!is_capture_active());

        // 绑定本地 64B 块验证原子写入语义与 host_flags / flags 双字段互不干扰
        let block = SharedInputCoherenceBlock {
            magic: AtomicU32::new(COHERENCE_MAGIC),
            version: AtomicU32::new(COHERENCE_VERSION),
            flags: AtomicU32::new(0),
            host_flags: AtomicU32::new(0),
            alt_combo_seq: AtomicU64::new(0),
            reserved1: AtomicU64::new(0),
            padding: [0u8; 32],
        };
        let ptr = &block as *const SharedInputCoherenceBlock as *mut SharedInputCoherenceBlock;
        let prev = COHERENCE_PTR.swap(ptr, Ordering::AcqRel);
        notify_alt_combo_consumed();
        notify_alt_combo_consumed();
        set_quick_switch_flags(true, true);
        assert_eq!(block.alt_combo_seq.load(Ordering::Acquire), 2);
        assert_eq!(
            block.flags.load(Ordering::Acquire),
            COHERENCE_FLAG_QUICK_SWITCH_ACTIVE | COHERENCE_FLAG_QUICK_SWITCH_SEARCH_LOCKED
        );
        assert!(!is_capture_active());

        block
            .host_flags
            .store(COHERENCE_FLAG_HOST_CAPTURE_ACTIVE, Ordering::Release);
        assert!(is_capture_active());
        set_quick_switch_flags(false, true);
        assert_eq!(block.flags.load(Ordering::Acquire), 0);
        assert!(is_capture_active());

        block.host_flags.store(0, Ordering::Release);
        assert!(!is_capture_active());
        COHERENCE_PTR.store(prev, Ordering::Release);
    }
}
