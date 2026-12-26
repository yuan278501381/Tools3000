// ─────────────────────────────────────────────────────────────────────────────
// virtual_desktop.rs — Windows 10/11 虚拟桌面 DWMWA_CLOAKED 与跨桌面平滑呼出底座
//
// 职责 (x64 & ARM64 原生通用，零额外 Cargo.toml feature 依赖):
//   1. `is_window_cloaked` — 查询 DWM `DWMWA_CLOAKED` 位掩码识别跨桌面隐藏窗口；
//   2. `query_current_virtual_desktop_guid` — 纯只读查询注册表 `VirtualDesktopIDs` 与
//      `CurrentVirtualDesktop`，90% 单桌面场景（< 32 字节）零 COM 调用直接短路；
//   3. `should_migrate_window_to_current_desktop` — 离线可单测纯策略裁决函数；
//   4. `ensure_window_on_current_virtual_desktop` — 多虚拟桌面场景下通过 Windows 公开稳定
//      COM 接口 `IVirtualDesktopManager` 将隐藏常驻窗无感迁入当前激活桌面，彻底消除拽回原桌面。
// ─────────────────────────────────────────────────────────────────────────────

use core::ffi::c_void;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetWindowLongPtrW, IsWindow, GA_ROOT, GWL_STYLE, WS_CHILD,
};

const HKEY_CURRENT_USER_RAW: isize = -2147483647_isize; // 0x80000001
const RRF_RT_REG_BINARY_FLAG: u32 = 0x0000_0008;
const VIRTUAL_DESKTOPS_SUBKEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";
const MAX_VIRTUAL_DESKTOP_IDS_BYTES: usize = 16 * 64;

const COINIT_APARTMENTTHREADED: u32 = 0x2;
const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
const CLSCTX_INPROC_SERVER: u32 = 0x1;
const S_OK_RAW: i32 = 0;
const S_FALSE_RAW: i32 = 1;
const RPC_E_CHANGED_MODE_RAW: i32 = 0x8001_0106u32 as i32;

/// 与 Win32 `GUID` 100% 内存布局及 4 字节对齐等价的 `#[repr(C)]` 结构（x64 / ARM64 通用）
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawGuid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

impl RawGuid {
    #[inline]
    const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self {
            data1: u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            data2: u16::from_le_bytes([bytes[4], bytes[5]]),
            data3: u16::from_le_bytes([bytes[6], bytes[7]]),
            data4: [
                bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14],
                bytes[15],
            ],
        }
    }
}

/// Windows 公开稳定 CLSID_VirtualDesktopManager (`{AA509086-5CA9-4C25-8F95-589D3C07B48A}`)
const CLSID_VIRTUAL_DESKTOP_MANAGER: RawGuid = RawGuid {
    data1: 0xAA50_9086,
    data2: 0x5CA9,
    data3: 0x4C25,
    data4: [0x8F, 0x95, 0x58, 0x9D, 0x3C, 0x07, 0xB4, 0x8A],
};

/// Windows 公开稳定 IID_IVirtualDesktopManager (`{A5CD92FF-29BE-454C-8D04-D82879FB3F1B}`)
const IID_IVIRTUAL_DESKTOP_MANAGER: RawGuid = RawGuid {
    data1: 0xA5CD_92FF,
    data2: 0x29BE,
    data3: 0x454C,
    data4: [0x8D, 0x04, 0xD8, 0x28, 0x79, 0xFB, 0x3F, 0x1B],
};

#[repr(C)]
#[allow(dead_code)]
struct IVirtualDesktopManagerVtbl {
    query_interface: unsafe extern "system" fn(
        this: *mut IVirtualDesktopManagerRaw,
        riid: *const RawGuid,
        ppv: *mut *mut c_void,
    ) -> i32,
    add_ref: unsafe extern "system" fn(this: *mut IVirtualDesktopManagerRaw) -> u32,
    release: unsafe extern "system" fn(this: *mut IVirtualDesktopManagerRaw) -> u32,
    is_window_on_current_virtual_desktop: unsafe extern "system" fn(
        this: *mut IVirtualDesktopManagerRaw,
        top_level_window: HWND,
        on_current_desktop: *mut i32,
    ) -> i32,
    get_window_desktop_id: unsafe extern "system" fn(
        this: *mut IVirtualDesktopManagerRaw,
        top_level_window: HWND,
        desktop_id: *mut RawGuid,
    ) -> i32,
    move_window_to_desktop: unsafe extern "system" fn(
        this: *mut IVirtualDesktopManagerRaw,
        top_level_window: HWND,
        desktop_id: *const RawGuid,
    ) -> i32,
}

#[repr(C)]
struct IVirtualDesktopManagerRaw {
    lp_vtbl: *const IVirtualDesktopManagerVtbl,
}

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        hkey: isize,
        lp_sub_key: *const u16,
        lp_value: *const u16,
        dw_flags: u32,
        pdw_type: *mut u32,
        pv_data: *mut c_void,
        pcb_data: *mut u32,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn ProcessIdToSessionId(dw_process_id: u32, p_session_id: *mut u32) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pv_reserved: *const c_void, dw_co_init: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const RawGuid,
        p_unk_outer: *mut c_void,
        dw_cls_context: u32,
        riid: *const RawGuid,
        ppv: *mut *mut c_void,
    ) -> i32;
}

struct ComApartmentGuard {
    owned: bool,
    usable: bool,
}

impl ComApartmentGuard {
    fn enter() -> Self {
        let hr = unsafe {
            CoInitializeEx(
                std::ptr::null(),
                COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
            )
        };
        let owned = hr == S_OK_RAW || hr == S_FALSE_RAW;
        let usable = owned || hr == RPC_E_CHANGED_MODE_RAW;
        Self { owned, usable }
    }
}

impl Drop for ComApartmentGuard {
    fn drop(&mut self) {
        if self.owned {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct ComVdmGuard {
    ptr: *mut IVirtualDesktopManagerRaw,
}

impl ComVdmGuard {
    fn create() -> Option<Self> {
        let mut raw: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            CoCreateInstance(
                &CLSID_VIRTUAL_DESKTOP_MANAGER,
                std::ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IVIRTUAL_DESKTOP_MANAGER,
                &mut raw,
            )
        };
        if hr < 0 || raw.is_null() {
            return None;
        }
        Some(Self {
            ptr: raw.cast::<IVirtualDesktopManagerRaw>(),
        })
    }

    fn is_window_on_current_desktop(&self, hwnd: HWND) -> Option<bool> {
        let mut on_current: i32 = 1;
        let hr = unsafe {
            let vtbl = (*self.ptr).lp_vtbl;
            ((*vtbl).is_window_on_current_virtual_desktop)(self.ptr, hwnd, &mut on_current)
        };
        if hr < 0 {
            None
        } else {
            Some(on_current != 0)
        }
    }

    fn move_window_to_desktop(&self, hwnd: HWND, desktop_id: [u8; 16]) -> bool {
        let guid = RawGuid::from_bytes(desktop_id);
        let hr = unsafe {
            let vtbl = (*self.ptr).lp_vtbl;
            ((*vtbl).move_window_to_desktop)(self.ptr, hwnd, &guid)
        };
        hr >= 0
    }
}

impl Drop for ComVdmGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                let vtbl = (*self.ptr).lp_vtbl;
                ((*vtbl).release)(self.ptr);
            }
            self.ptr = std::ptr::null_mut();
        }
    }
}

fn query_hkcu_binary(sub_key: &str, value_name: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let sub_key_w: Vec<u16> = sub_key.encode_utf16().chain(std::iter::once(0)).collect();
    let val_w: Vec<u16> = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut cb: u32 = 0;
    let status_size = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER_RAW,
            sub_key_w.as_ptr(),
            val_w.as_ptr(),
            RRF_RT_REG_BINARY_FLAG,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut cb,
        )
    };
    if status_size != 0 || cb == 0 || (cb as usize) > max_bytes {
        return None;
    }
    let mut buf = vec![0u8; cb as usize];
    let mut cb_read = cb;
    let status_read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER_RAW,
            sub_key_w.as_ptr(),
            val_w.as_ptr(),
            RRF_RT_REG_BINARY_FLAG,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut cb_read,
        )
    };
    if status_read != 0 {
        return None;
    }
    buf.truncate(cb_read as usize);
    Some(buf)
}

fn is_valid_top_level_window(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return false;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        if (style & (WS_CHILD.0 as isize)) != 0 {
            return false;
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        !root.0.is_null() && root == hwnd
    }
}

/// 纯函数：从注册表 `VirtualDesktopIDs` 与 `CurrentVirtualDesktop` 原始字节流解析当前激活桌面 GUID。
/// 若系统不足 2 个虚拟桌面（`desktop_ids.len() < 32`）或当前 GUID 无效，立即返回 `None`。
pub(crate) fn parse_current_desktop_guid_from_registry_bytes(
    desktop_ids: &[u8],
    current_desktop: &[u8],
) -> Option<[u8; 16]> {
    if desktop_ids.len() < 32 || current_desktop.len() != 16 {
        return None;
    }
    if current_desktop.iter().all(|&b| b == 0) {
        return None;
    }
    let mut guid = [0u8; 16];
    guid.copy_from_slice(current_desktop);
    if desktop_ids.chunks_exact(16).any(|chunk| chunk == guid) {
        Some(guid)
    } else {
        None
    }
}

/// 查询窗口是否被 DWM 遮蔽隐藏（`DWMWA_CLOAKED`，例如位于非当前虚拟桌面或 UWP 挂起态）
pub fn is_window_cloaked(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return false;
    }
    let mut cloaked: u32 = 0;
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
    };
    ok && cloaked != 0
}

/// 纯只读查询当前激活虚拟桌面 GUID：
/// - 从 `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops` 读取 `VirtualDesktopIDs`；
/// - 若不足 2 个虚拟桌面（`desktop_ids.len() < 32`），直接返回 `None` 实现单桌面场景零开销短路；
/// - 兼容旧版 Win10 `SessionInfo\<SessionId>\VirtualDesktops\CurrentVirtualDesktop` 回退读取。
pub fn query_current_virtual_desktop_guid() -> Option<[u8; 16]> {
    let desktop_ids = query_hkcu_binary(
        VIRTUAL_DESKTOPS_SUBKEY,
        "VirtualDesktopIDs",
        MAX_VIRTUAL_DESKTOP_IDS_BYTES,
    )?;
    if desktop_ids.len() < 32 {
        return None;
    }

    let current = query_hkcu_binary(VIRTUAL_DESKTOPS_SUBKEY, "CurrentVirtualDesktop", 16)
        .or_else(|| {
            let mut session_id: u32 = 0;
            let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session_id) != 0 };
            if !ok {
                return None;
            }
            let session_key = format!(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\SessionInfo\\{}\\VirtualDesktops",
                session_id
            );
            query_hkcu_binary(&session_key, "CurrentVirtualDesktop", 16)
        })?;

    parse_current_desktop_guid_from_registry_bytes(&desktop_ids, &current)
}

/// 纯函数策略裁决：决定是否应将窗口跨虚拟桌面迁移至当前激活桌面（支持 100% 离线单测）
#[inline]
pub const fn should_migrate_window_to_current_desktop(
    is_valid_top_level: bool,
    on_current_desktop: bool,
    current_desktop_guid: Option<[u8; 16]>,
) -> Option<[u8; 16]> {
    if !is_valid_top_level || on_current_desktop {
        return None;
    }
    current_desktop_guid
}

/// 通过公开 COM `IVirtualDesktopManager` 查询窗口是否位于当前激活虚拟桌面（失败安全兜底 `true`）
pub fn is_window_on_current_virtual_desktop(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return true;
    }
    let com = ComApartmentGuard::enter();
    if !com.usable {
        return true;
    }
    let Some(vdm) = ComVdmGuard::create() else {
        return true;
    };
    vdm.is_window_on_current_desktop(hwnd).unwrap_or(true)
}

/// 跨虚拟桌面平滑呼出守卫：
/// - 单桌面环境经注册表快路径 0 COM 调用直接返回 `false`；
/// - 多桌面环境若目标顶层窗口不在当前激活桌面，调用 `IVirtualDesktopManager::MoveWindowToDesktop`
///   将窗口无感迁入当前桌面，返回 `true` 表示实际完成了跨桌面迁移。
pub fn ensure_window_on_current_virtual_desktop(hwnd: HWND) -> bool {
    if !is_valid_top_level_window(hwnd) {
        return false;
    }
    let Some(current_guid) = query_current_virtual_desktop_guid() else {
        return false;
    };
    let com = ComApartmentGuard::enter();
    if !com.usable {
        return false;
    }
    let Some(vdm) = ComVdmGuard::create() else {
        return false;
    };
    let Some(on_current) = vdm.is_window_on_current_desktop(hwnd) else {
        return false;
    };
    let Some(target_guid) =
        should_migrate_window_to_current_desktop(true, on_current, Some(current_guid))
    else {
        return false;
    };
    vdm.move_window_to_desktop(hwnd, target_guid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_decision_guards_single_desktop_invalid_hwnd_and_same_desktop() {
        let desktop_a: [u8; 16] = [
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E,
            0x0F, 0x10,
        ];
        let desktop_b: [u8; 16] = [
            0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E,
            0x1F, 0x20,
        ];

        // 1. 单桌面（current_desktop_guid == None）、无效/非顶层句柄、同桌面一律拦截不迁移
        assert_eq!(
            should_migrate_window_to_current_desktop(true, false, None),
            None
        );
        assert_eq!(
            should_migrate_window_to_current_desktop(false, false, Some(desktop_b)),
            None
        );
        assert_eq!(
            should_migrate_window_to_current_desktop(true, true, Some(desktop_b)),
            None
        );

        // 2. 合法顶层窗口位于其他桌面且多桌面当前 GUID 有效 -> 返回目标当前桌面 GUID
        assert_eq!(
            should_migrate_window_to_current_desktop(true, false, Some(desktop_b)),
            Some(desktop_b)
        );

        // 3. 注册表原始字节流解析守卫：单桌面 (< 32 字节) 短路，双桌面精准命中
        assert_eq!(
            parse_current_desktop_guid_from_registry_bytes(&desktop_a, &desktop_a),
            None
        );
        let mut two_desktops = Vec::with_capacity(32);
        two_desktops.extend_from_slice(&desktop_a);
        two_desktops.extend_from_slice(&desktop_b);
        assert_eq!(
            parse_current_desktop_guid_from_registry_bytes(&two_desktops, &desktop_b),
            Some(desktop_b)
        );
        assert_eq!(
            parse_current_desktop_guid_from_registry_bytes(&two_desktops, &[0u8; 16]),
            None
        );
        assert_eq!(
            parse_current_desktop_guid_from_registry_bytes(&two_desktops, &[0x99u8; 16]),
            None
        );

        // 4. 空句柄实机防崩冒烟
        let null_hwnd = HWND(std::ptr::null_mut());
        assert!(!is_window_cloaked(null_hwnd));
        assert!(is_window_on_current_virtual_desktop(null_hwnd));
        assert!(!ensure_window_on_current_virtual_desktop(null_hwnd));
    }
}
