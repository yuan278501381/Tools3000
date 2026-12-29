//! 多代 Windows 虚拟桌面原生 COM 直切、拓扑查询与兜底引擎 (`VirtualDesktopController`)。
//!
//! 严格对照原 C++ `src/core/utils/VirtualDesktopController.{h,cpp}`：
//! 1. **权威注册表拓扑查询**：读取 `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops`
//!    的 `VirtualDesktopIDs` 与 `CurrentVirtualDesktop`（支持可注入 `registry_base` 零污染单测）；
//! 2. **多代 COM `IVirtualDesktopManagerInternal` 5 组精确 IID + 双家族 vtable**：
//!    - Family A（无 `HMONITOR` 参数）：Win10 1607~22H2 + Win11 22H2/23H2/24H2/25H2/26320+；
//!    - Family B（带前导 `HMONITOR` 参数）：Win11 21H2 / 早期 22H2 (Build 22000~22621)；
//!    - 仅访问跨代稳定 Slot 3..9 (`GetCount`/`GetCurrentDesktop`/`GetDesktops`/`SwitchDesktop`)；
//! 3. **公开 `IVirtualDesktopManager` 窗口跨桌面检测与 `MoveWindowToDesktop` 无感迁入**；
//! 4. **未知 OS Build 兜底**：COM 全家族返回 `E_NOINTERFACE` 时自动回退分步 `Win+Ctrl+Left/Right`；
//! 5. **全链路兼容 x64 与 ARM64**（`extern "system"` 标准 ABI，按需动态探测 `dwmapi.dll`）。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use windows::core::GUID;

/// 默认 Windows 虚拟桌面注册表根路径。
pub const DEFAULT_VIRTUAL_DESKTOPS_REG_BASE: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";

/// 虚拟桌面切换路径规划结果（纯函数计算，支持离线单元测试）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VirtualDesktopSwitchPlan {
    pub should_switch: bool,
    pub target_index: i32,
    /// 兜底键盘步数：正数=向右(`VK_RIGHT`)，负数=向左(`VK_LEFT`)。
    pub key_steps: i32,
    pub wrapped: bool,
}

/// 当前系统虚拟桌面拓扑快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VirtualDesktopTopologySnapshot {
    pub desktop_ids: Vec<GUID>,
    pub desktop_names: Vec<String>,
    pub current_index: i32,
}

/// 跨桌面迁移策略裁决结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualDesktopMigrationDecision {
    pub should_migrate: bool,
    pub target_desktop_id: GUID,
}

/// 将 16 字节 Windows GUID 解析为大括号小写标准字符串 `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`。
pub fn format_guid_braced(guid: &GUID) -> String {
    format!(
        "{{{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}}}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4[0],
        guid.data4[1],
        guid.data4[2],
        guid.data4[3],
        guid.data4[4],
        guid.data4[5],
        guid.data4[6],
        guid.data4[7],
    )
}

/// 从 16 字节小端缓冲区解析 GUID。
pub fn guid_from_le_bytes(bytes: &[u8]) -> Option<GUID> {
    if bytes.len() != 16 {
        return None;
    }
    let d1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    let d4 = [
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
    ];
    Some(GUID::from_values(d1, d2, d3, d4))
}

/// 将 GUID 序列化为 16 字节小端表示。
pub fn guid_to_le_bytes(guid: &GUID) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&guid.data1.to_le_bytes());
    out[4..6].copy_from_slice(&guid.data2.to_le_bytes());
    out[6..8].copy_from_slice(&guid.data3.to_le_bytes());
    out[8..16].copy_from_slice(&guid.data4);
    out
}

/// 5 组多代 Win10/Win11 `IVirtualDesktopManagerInternal` IID 与 vtable 布局描述。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VdmInternalCandidate {
    pub mgr_iid: GUID,
    pub desktop_iid: GUID,
    pub takes_monitor: bool,
    pub tag: &'static str,
}

const IID_DESKTOP_WIN11_MODERN: GUID = GUID::from_u128(0x3F07F4BE_B107_441A_AF0F_39D82529072C);
const IID_DESKTOP_WIN11_EARLY: GUID = GUID::from_u128(0x536D3495_B208_4CC9_AE26_DE8111275BF8);
const IID_DESKTOP_WIN10: GUID = GUID::from_u128(0xFF72FFDD_BE7E_43FC_9C03_AD81681E88E4);

/// 5 组精确 IID 候选表（与原 C++ `kVdmCandidates` 1:1 对齐）。
pub const VDM_INTERNAL_CANDIDATES: [VdmInternalCandidate; 5] = [
    // 1. Win11 23H2 / 24H2 / 25H2 / Insider 26100~26320+
    VdmInternalCandidate {
        mgr_iid: GUID::from_u128(0x53F5CA0B_158F_4124_900C_057158060B27),
        desktop_iid: IID_DESKTOP_WIN11_MODERN,
        takes_monitor: false,
        tag: "win11_23h2_24h2",
    },
    // 2. Win11 22H2 / 23H2 mid-cycle
    VdmInternalCandidate {
        mgr_iid: GUID::from_u128(0xA3175A2D_899C_4A81_97B9_9F3E54904970),
        desktop_iid: IID_DESKTOP_WIN11_MODERN,
        takes_monitor: false,
        tag: "win11_22h2_23h2",
    },
    // 3. Win11 21H2 / 早期 22H2（带前导 HMONITOR 参数）
    VdmInternalCandidate {
        mgr_iid: GUID::from_u128(0xB2F925B9_5A0F_4D2E_9F4D_2B1507593C10),
        desktop_iid: IID_DESKTOP_WIN11_EARLY,
        takes_monitor: true,
        tag: "win11_21h2_with_mon",
    },
    // 4. Win10 2004~22H2 (Build 19041~19045)
    VdmInternalCandidate {
        mgr_iid: GUID::from_u128(0xF31574D6_B682_4CDC_BD56_1827860ABEC6),
        desktop_iid: IID_DESKTOP_WIN10,
        takes_monitor: false,
        tag: "win10_2004_22h2",
    },
    // 5. Win10 1607~1909 (Build 14393~18363)
    VdmInternalCandidate {
        mgr_iid: GUID::from_u128(0xAF8DA486_95BB_4460_B3B7_6E7A6B2962B5),
        desktop_iid: IID_DESKTOP_WIN10,
        takes_monitor: false,
        tag: "win10_1607_1909",
    },
];

/// 虚拟桌面控制器（单一事实源 SSOT）。
pub struct VirtualDesktopController {
    loop_enabled: AtomicBool,
}

impl Default for VirtualDesktopController {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualDesktopController {
    pub const fn new() -> Self {
        Self {
            loop_enabled: AtomicBool::new(true),
        }
    }

    pub fn set_loop_enabled(&self, enabled: bool) {
        self.loop_enabled.store(enabled, Ordering::Release);
    }

    pub fn is_loop_enabled(&self) -> bool {
        self.loop_enabled.load(Ordering::Acquire)
    }

    /// 纯策略计算：根据当前索引、桌面总数、切换方向与循环开关规划目标索引及兜底步数。
    pub fn compute_switch_plan(
        current_index: i32,
        desktop_count: i32,
        next: bool,
        wrap_around: bool,
    ) -> VirtualDesktopSwitchPlan {
        if desktop_count < 2 || current_index < 0 || current_index >= desktop_count {
            return VirtualDesktopSwitchPlan {
                should_switch: false,
                target_index: -1,
                key_steps: 0,
                wrapped: false,
            };
        }

        if next {
            if current_index + 1 < desktop_count {
                VirtualDesktopSwitchPlan {
                    should_switch: true,
                    target_index: current_index + 1,
                    key_steps: 1,
                    wrapped: false,
                }
            } else if wrap_around {
                VirtualDesktopSwitchPlan {
                    should_switch: true,
                    target_index: 0,
                    key_steps: -(desktop_count - 1),
                    wrapped: true,
                }
            } else {
                VirtualDesktopSwitchPlan {
                    should_switch: false,
                    target_index: -1,
                    key_steps: 0,
                    wrapped: false,
                }
            }
        } else if current_index > 0 {
            VirtualDesktopSwitchPlan {
                should_switch: true,
                target_index: current_index - 1,
                key_steps: -1,
                wrapped: false,
            }
        } else if wrap_around {
            VirtualDesktopSwitchPlan {
                should_switch: true,
                target_index: desktop_count - 1,
                key_steps: desktop_count - 1,
                wrapped: true,
            }
        } else {
            VirtualDesktopSwitchPlan {
                should_switch: false,
                target_index: -1,
                key_steps: 0,
                wrapped: false,
            }
        }
    }

    /// 纯策略计算：裁决非当前桌面顶层窗口是否需要无感迁入当前激活桌面。
    pub fn decide_window_desktop_migration(
        is_top_level_window: bool,
        is_on_current_desktop: bool,
        topology: &VirtualDesktopTopologySnapshot,
    ) -> VirtualDesktopMigrationDecision {
        let none = VirtualDesktopMigrationDecision {
            should_migrate: false,
            target_desktop_id: GUID::zeroed(),
        };
        if !is_top_level_window || is_on_current_desktop {
            return none;
        }
        if topology.desktop_ids.len() < 2
            || topology.current_index < 0
            || (topology.current_index as usize) >= topology.desktop_ids.len()
        {
            return none;
        }
        VirtualDesktopMigrationDecision {
            should_migrate: true,
            target_desktop_id: topology.desktop_ids[topology.current_index as usize],
        }
    }

    /// 纯只读从 Windows 注册表读取虚拟桌面列表与当前激活索引（支持注入注册表根路径做隔离测试，
    /// 真实系统查询自动补 Win10 `SessionInfo\<sid>\VirtualDesktops` 回退）。
    pub fn query_registry_topology(registry_base: Option<&str>) -> VirtualDesktopTopologySnapshot {
        let base = registry_base.unwrap_or(DEFAULT_VIRTUAL_DESKTOPS_REG_BASE);
        let mut snap = VirtualDesktopTopologySnapshot::default();
        #[cfg(windows)]
        {
            let root_key_opt = windows_registry::CURRENT_USER.open(base).ok();
            let mut current_guid = root_key_opt
                .as_ref()
                .and_then(|rk| rk.get_value("CurrentVirtualDesktop").ok())
                .and_then(|v| guid_from_le_bytes(&v));

            // Win10 回退：当主路径下无 CurrentVirtualDesktop 时查 SessionInfo\<sid>\VirtualDesktops
            if current_guid.is_none() && registry_base.is_none() {
                #[link(name = "kernel32")]
                unsafe extern "system" {
                    fn ProcessIdToSessionId(dw_process_id: u32, p_session_id: *mut u32) -> i32;
                }
                let mut sid = 0u32;
                if unsafe { ProcessIdToSessionId(std::process::id(), &mut sid) } != 0 {
                    let session_key = format!(
                        r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{sid}\VirtualDesktops"
                    );
                    current_guid = windows_registry::CURRENT_USER
                        .open(&session_key)
                        .ok()
                        .and_then(|sk| sk.get_value("CurrentVirtualDesktop").ok())
                        .and_then(|v| guid_from_le_bytes(&v));
                }
            }

            if let Some(root_key) = root_key_opt
                && let Ok(ids_val) = root_key.get_value("VirtualDesktopIDs")
            {
                let raw: &[u8] = &ids_val;
                for (idx, chunk) in raw.as_chunks::<16>().0.iter().enumerate() {
                    if let Some(guid) = guid_from_le_bytes(chunk) {
                        let braced = format_guid_braced(&guid);
                        let name_subkey = format!(r"{base}\Desktops\{braced}");
                        let custom_name = windows_registry::CURRENT_USER
                            .open(&name_subkey)
                            .ok()
                            .and_then(|dk| dk.get_string("Name").ok())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| format!("Desktop {}", idx + 1));

                        if current_guid.as_ref() == Some(&guid) {
                            snap.current_index = idx as i32;
                        }
                        snap.desktop_ids.push(guid);
                        snap.desktop_names.push(custom_name);
                    }
                }
            }

            if snap.desktop_ids.is_empty()
                && let Some(cur) = current_guid
            {
                snap.desktop_ids.push(cur);
                snap.desktop_names.push("Desktop 1".to_string());
                snap.current_index = 0;
            }
        }
        #[cfg(not(windows))]
        {
            let _ = base;
        }
        snap
    }

    /// 输出与 GPUI `windowManager.getVirtualDesktops` / `auditBindings` 完全对齐的 JSON 快照。
    pub fn query_virtual_desktops_json(registry_base: Option<&str>) -> Value {
        let vdm_available = Self::probe_com_interface_available().is_some();
        let topo = Self::query_registry_topology(registry_base);
        let mut desktops = Vec::with_capacity(topo.desktop_ids.len().max(1));

        for (idx, guid) in topo.desktop_ids.iter().enumerate() {
            let id = format_guid_braced(guid);
            let name = topo
                .desktop_names
                .get(idx)
                .cloned()
                .unwrap_or_else(|| format!("Desktop {}", idx + 1));
            desktops.push(json!({
                "id": id,
                "index": idx,
                "name": name,
                "isCurrent": topo.current_index == idx as i32,
            }));
        }

        if desktops.is_empty() {
            desktops.push(json!({
                "id": "default",
                "index": 0,
                "name": "Desktop 1",
                "isCurrent": true,
            }));
        }
        let current_index = desktops
            .iter()
            .position(|d| d.get("isCurrent").and_then(Value::as_bool).unwrap_or(false))
            .unwrap_or(0);
        let current_id = desktops
            .get(current_index)
            .and_then(|d| d.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_string();

        json!({
            "desktops": desktops,
            "count": desktops.len(),
            "currentIndex": current_index,
            "currentId": current_id,
            "vdmAvailable": vdm_available,
        })
    }

    /// 查询窗口是否处于 DWM 隐藏遮蔽态（`DWMWA_CLOAKED` = 14）。
    pub fn is_window_cloaked(hwnd_raw: isize) -> bool {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::System::LibraryLoader::{
                GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
            };
            use windows::Win32::UI::WindowsAndMessaging::IsWindow;
            use windows::core::{HRESULT, PCWSTR, s};

            if hwnd_raw == 0 {
                return false;
            }
            let hwnd = HWND(hwnd_raw as *mut c_void);
            if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                return false;
            }
            type DwmGetWindowAttrFn =
                unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> HRESULT;
            let dwm_name: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
            let Ok(hmod) =
                (unsafe { LoadLibraryExW(PCWSTR(dwm_name.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) })
            else {
                return false;
            };
            let Some(proc_fn) = (unsafe { GetProcAddress(hmod, s!("DwmGetWindowAttribute")) }) else {
                return false;
            };
            let func: DwmGetWindowAttrFn = unsafe { std::mem::transmute(proc_fn) };
            let mut cloaked: u32 = 0;
            const DWMWA_CLOAKED: u32 = 14;
            let hr = unsafe {
                func(
                    hwnd,
                    DWMWA_CLOAKED,
                    &mut cloaked as *mut u32 as *mut c_void,
                    std::mem::size_of::<u32>() as u32,
                )
            };
            hr.is_ok() && cloaked != 0
        }
        #[cfg(not(windows))]
        {
            let _ = hwnd_raw;
            false
        }
    }

    /// 通过公开 `IVirtualDesktopManager` 判断窗口是否位于当前激活虚拟桌面（失败默认返回 `true`）。
    pub fn is_window_on_current_virtual_desktop(hwnd_raw: isize) -> bool {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            };
            use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
            use windows::Win32::UI::WindowsAndMessaging::IsWindow;
            use windows::core::BOOL;

            if hwnd_raw == 0 {
                return true;
            }
            let hwnd = HWND(hwnd_raw as *mut c_void);
            if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                return true;
            }

            let init_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let should_uninit = init_hr.is_ok();
            let result = (|| -> bool {
                let Ok(vdm): Result<IVirtualDesktopManager, _> =
                    (unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_INPROC_SERVER) })
                else {
                    return true;
                };
                let Ok(on_cur): Result<BOOL, _> =
                    (unsafe { vdm.IsWindowOnCurrentVirtualDesktop(hwnd) })
                else {
                    return true;
                };
                on_cur.as_bool()
            })();
            if should_uninit {
                unsafe { CoUninitialize() };
            }
            result
        }
        #[cfg(not(windows))]
        {
            let _ = hwnd_raw;
            true
        }
    }

    /// 跨虚拟桌面平滑呼出守卫：仅多桌面且窗口位于非当前桌面时调用 `MoveWindowToDesktop`。
    pub fn ensure_window_on_current_virtual_desktop(hwnd_raw: isize) -> bool {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            };
            use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
            use windows::Win32::UI::WindowsAndMessaging::{
                GA_ROOT, GWL_STYLE, GetAncestor, GetWindowLongPtrW, IsWindow, WS_CHILD,
            };

            if hwnd_raw == 0 {
                return false;
            }
            let hwnd = HWND(hwnd_raw as *mut c_void);
            if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                return false;
            }
            let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
            let is_top_level =
                (style & WS_CHILD.0) == 0 && unsafe { GetAncestor(hwnd, GA_ROOT) } == hwnd;

            let topo = Self::query_registry_topology(None);
            if topo.desktop_ids.len() < 2 {
                return false;
            }

            let init_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let should_uninit = init_hr.is_ok();
            let migrated = (|| -> bool {
                let Ok(vdm): Result<IVirtualDesktopManager, _> =
                    (unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_INPROC_SERVER) })
                else {
                    return false;
                };
                let Ok(on_cur) = (unsafe { vdm.IsWindowOnCurrentVirtualDesktop(hwnd) }) else {
                    return false;
                };
                let decision = Self::decide_window_desktop_migration(
                    is_top_level,
                    on_cur.as_bool(),
                    &topo,
                );
                if !decision.should_migrate {
                    return false;
                }
                unsafe { vdm.MoveWindowToDesktop(hwnd, &decision.target_desktop_id) }.is_ok()
            })();
            if should_uninit {
                unsafe { CoUninitialize() };
            }
            migrated
        }
        #[cfg(not(windows))]
        {
            let _ = hwnd_raw;
            false
        }
    }

    /// 同步探测当前系统可用的 COM 虚拟桌面接口并返回 `(desktop_count, current_index)`。
    pub fn probe_com_interface_available() -> Option<(usize, i32)> {
        #[cfg(windows)]
        {
            win_com::probe_internal_or_public()
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    /// 判定给定进程名是否属于 19 款会拦截 `Win+Ctrl+Arrow` 的虚拟机/远控客户端。
    pub fn is_remote_or_vm_process_name(exe_name: &str) -> bool {
        let lower = exe_name.trim().to_ascii_lowercase();
        const VM_OR_REMOTE_EXES: [&str; 19] = [
            "vmconnect.exe",
            "mstsc.exe",
            "msrdc.exe",
            "msrdcw.exe",
            "vmware.exe",
            "vmware-vmx.exe",
            "vmware-remotemks.exe",
            "vmware-view.exe",
            "virtualboxvm.exe",
            "virtualbox.exe",
            "parsec.exe",
            "moonlight.exe",
            "wfica32.exe",
            "cdviewer.exe",
            "qemu-system-x86_64.exe",
            "qemu-system-aarch64.exe",
            "anydesk.exe",
            "teamviewer.exe",
            "todesk.exe",
        ];
        VM_OR_REMOTE_EXES.iter().any(|&name| name == lower)
    }

    /// 切换虚拟桌面：优先 5 组多代 COM `IVirtualDesktopManagerInternal::SwitchDesktop` 零键盘直切，
    /// 未知 Build 自动降级分步 `Win+Ctrl+Left/Right` 快捷键（含 19 款 VM/远控焦点让渡与防卡键自愈）。
    pub fn switch_desktop(&self, next: bool) -> bool {
        let wrap = self.is_loop_enabled();
        Self::execute_switch_sync(next, wrap)
    }

    /// 异步非阻塞切换虚拟桌面（适合低级键鼠钩子 / 热键热路径，不阻塞主消息循环）。
    pub fn switch_desktop_async(&self, next: bool) {
        let wrap = self.is_loop_enabled();
        let _ = std::thread::Builder::new()
            .name("t3k-vdesktop-switch".to_string())
            .spawn(move || {
                let _ = Self::execute_switch_sync(next, wrap);
            });
    }

    fn execute_switch_sync(next: bool, wrap: bool) -> bool {
        #[cfg(windows)]
        {
            if let Some(switched) = win_com::try_switch_desktop_com(next, wrap) {
                return switched;
            }
            let topo = Self::query_registry_topology(None);
            let steps = if !topo.desktop_ids.is_empty() && topo.current_index >= 0 {
                let plan = Self::compute_switch_plan(
                    topo.current_index,
                    topo.desktop_ids.len() as i32,
                    next,
                    wrap,
                );
                if !plan.should_switch || plan.key_steps == 0 {
                    return false;
                }
                plan.key_steps
            } else if next {
                1
            } else {
                -1
            };
            win_com::send_win_ctrl_arrow_fallback(steps)
        }
        #[cfg(not(windows))]
        {
            let _ = (next, wrap);
            false
        }
    }
}

#[cfg(windows)]
mod win_com {
    use std::ffi::c_void;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance,
        CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::UI::Shell::VirtualDesktopManager;
    use windows::core::{GUID, HRESULT, IUnknown, Interface};

    use super::VDM_INTERNAL_CANDIDATES;

    const CLSID_IMMERSIVE_SHELL: GUID = GUID::from_u128(0xC2F03A33_21F5_47FA_B4BB_156362A2F239);
    const CLSID_VDM_INTERNAL: GUID = GUID::from_u128(0xC5E0CDCA_7B6E_41B2_9FC4_D93975CC467B);
    const IID_ISERVICE_PROVIDER: GUID = GUID::from_u128(0x6D5140C1_7436_11CE_8034_00AA006009FA);

    #[repr(C)]
    struct ComPtrRaw {
        vtbl: *const *const c_void,
    }

    unsafe fn release_raw(ptr: *mut c_void) {
        if ptr.is_null() {
            return;
        }
        let vtbl = unsafe { (*(ptr as *const ComPtrRaw)).vtbl };
        let release_fn: unsafe extern "system" fn(*mut c_void) -> u32 =
            unsafe { std::mem::transmute(*vtbl.add(2)) };
        unsafe {
            release_fn(ptr);
        }
    }

    unsafe fn qi_raw(ptr: *mut c_void, iid: &GUID) -> Option<*mut c_void> {
        if ptr.is_null() {
            return None;
        }
        let vtbl = unsafe { (*(ptr as *const ComPtrRaw)).vtbl };
        let qi_fn: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
            unsafe { std::mem::transmute(*vtbl.add(0)) };
        let mut out: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { qi_fn(ptr, iid as *const GUID, &mut out) };
        if hr.is_ok() && !out.is_null() {
            Some(out)
        } else {
            None
        }
    }

    unsafe fn query_service_raw(
        sp: *mut c_void,
        service_id: &GUID,
        riid: &GUID,
    ) -> Option<*mut c_void> {
        if sp.is_null() {
            return None;
        }
        // IServiceProvider: Slot 0..2 IUnknown, Slot 3 QueryService(guidService, riid, ppv)
        let vtbl = unsafe { (*(sp as *const ComPtrRaw)).vtbl };
        let qs_fn: unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = unsafe { std::mem::transmute(*vtbl.add(3)) };
        let mut out: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { qs_fn(sp, service_id as *const GUID, riid as *const GUID, &mut out) };
        if hr.is_ok() && !out.is_null() {
            Some(out)
        } else {
            None
        }
    }

    unsafe fn get_desktop_id(desktop_ptr: *mut c_void) -> Option<GUID> {
        if desktop_ptr.is_null() {
            return None;
        }
        // IVirtualDesktopMinimal: Slot 3 IsViewVisible, Slot 4 GetId(GUID*)
        let vtbl = unsafe { (*(desktop_ptr as *const ComPtrRaw)).vtbl };
        let get_id_fn: unsafe extern "system" fn(*mut c_void, *mut GUID) -> HRESULT =
            unsafe { std::mem::transmute(*vtbl.add(4)) };
        let mut id = GUID::zeroed();
        let hr = unsafe { get_id_fn(desktop_ptr, &mut id) };
        hr.is_ok().then_some(id)
    }

    unsafe fn object_array_collect(obj_arr: *mut c_void, desktop_iid: &GUID) -> Vec<*mut c_void> {
        if obj_arr.is_null() {
            return Vec::new();
        }
        // IObjectArray: Slot 3 GetCount(UINT*), Slot 4 GetAt(UINT, REFIID, void**)
        let vtbl = unsafe { (*(obj_arr as *const ComPtrRaw)).vtbl };
        let get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT =
            unsafe { std::mem::transmute(*vtbl.add(3)) };
        let get_at: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = unsafe { std::mem::transmute(*vtbl.add(4)) };

        let mut count = 0u32;
        if unsafe { get_count(obj_arr, &mut count) }.is_err() || count == 0 || count > 256 {
            return Vec::new();
        }
        let mut items = Vec::with_capacity(count as usize);
        for i in 0..count {
            let mut elem: *mut c_void = std::ptr::null_mut();
            if unsafe { get_at(obj_arr, i, desktop_iid as *const GUID, &mut elem) }.is_ok()
                && !elem.is_null()
            {
                items.push(elem);
            }
        }
        items
    }

    pub fn probe_internal_or_public() -> Option<(usize, i32)> {
        let init_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let should_uninit = init_hr.is_ok();
        let res = unsafe { run_internal_com_action(true, true, true) };
        if let Some((count, cur, _)) = res {
            if should_uninit {
                unsafe { CoUninitialize() };
            }
            return Some((count, cur));
        }
        let public_ok = unsafe {
            CoCreateInstance::<_, IUnknown>(&VirtualDesktopManager, None, CLSCTX_INPROC_SERVER)
        }
        .is_ok();
        if should_uninit {
            unsafe { CoUninitialize() };
        }
        public_ok.then_some((1, 0))
    }

    pub fn try_switch_desktop_com(next: bool, wrap_around: bool) -> Option<bool> {
        let init_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let should_uninit = init_hr.is_ok();
        let res = unsafe { run_internal_com_action(false, next, wrap_around) };
        if should_uninit {
            unsafe { CoUninitialize() };
        }
        res.map(|(_, _, switched)| switched)
    }

    unsafe fn run_internal_com_action(
        probe_only: bool,
        next: bool,
        wrap_around: bool,
    ) -> Option<(usize, i32, bool)> {
        let shell_unk: IUnknown =
            unsafe { CoCreateInstance(&CLSID_IMMERSIVE_SHELL, None, CLSCTX_ALL) }.ok()?;
        let sp_ptr = unsafe { qi_raw(shell_unk.as_raw(), &IID_ISERVICE_PROVIDER) }?;

        let mut result: Option<(usize, i32, bool)> = None;
        for cand in VDM_INTERNAL_CANDIDATES {
            let Some(mgr_ptr) =
                (unsafe { query_service_raw(sp_ptr, &CLSID_VDM_INTERNAL, &cand.mgr_iid) })
            else {
                continue;
            };
            let vtbl = unsafe { (*(mgr_ptr as *const ComPtrRaw)).vtbl };

            // Slot 6: GetCurrentDesktop, Slot 7: GetDesktops, Slot 9: SwitchDesktop
            let mut cur_desktop: *mut c_void = std::ptr::null_mut();
            let mut desktop_arr: *mut c_void = std::ptr::null_mut();

            let hr_cur = if cand.takes_monitor {
                let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT =
                    unsafe { std::mem::transmute(*vtbl.add(6)) };
                unsafe { f(mgr_ptr, std::ptr::null_mut(), &mut cur_desktop) }
            } else {
                let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                    unsafe { std::mem::transmute(*vtbl.add(6)) };
                unsafe { f(mgr_ptr, &mut cur_desktop) }
            };

            let hr_arr = if cand.takes_monitor {
                let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT =
                    unsafe { std::mem::transmute(*vtbl.add(7)) };
                unsafe { f(mgr_ptr, std::ptr::null_mut(), &mut desktop_arr) }
            } else {
                let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                    unsafe { std::mem::transmute(*vtbl.add(7)) };
                unsafe { f(mgr_ptr, &mut desktop_arr) }
            };

            if hr_cur.is_ok() && hr_arr.is_ok() && !cur_desktop.is_null() && !desktop_arr.is_null() {
                let desktops = unsafe { object_array_collect(desktop_arr, &cand.desktop_iid) };
                let cur_id = unsafe { get_desktop_id(cur_desktop) };
                let mut cur_idx = -1i32;
                if let Some(cid) = cur_id {
                    for (i, d) in desktops.iter().enumerate() {
                        if unsafe { get_desktop_id(*d) } == Some(cid) {
                            cur_idx = i as i32;
                            break;
                        }
                    }
                }
                // 当 COM `GetCurrentDesktop` 返回 ID 未命中时，回退注册表权威当前索引（对齐 main）
                if cur_idx < 0 && !desktops.is_empty() {
                    let reg_topo = super::VirtualDesktopController::query_registry_topology(None);
                    if reg_topo.current_index >= 0
                        && (reg_topo.current_index as usize) < desktops.len()
                    {
                        cur_idx = reg_topo.current_index;
                    }
                }

                if probe_only {
                    result = Some((desktops.len(), cur_idx, false));
                } else {
                    let plan = super::VirtualDesktopController::compute_switch_plan(
                        cur_idx,
                        desktops.len() as i32,
                        next,
                        wrap_around,
                    );
                    if plan.should_switch
                        && let Some(&target_ptr) = desktops.get(plan.target_index as usize)
                    {
                        let sw_hr = if cand.takes_monitor {
                            let f: unsafe extern "system" fn(
                                *mut c_void,
                                *mut c_void,
                                *mut c_void,
                            ) -> HRESULT = unsafe { std::mem::transmute(*vtbl.add(9)) };
                            unsafe { f(mgr_ptr, std::ptr::null_mut(), target_ptr) }
                        } else {
                            let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
                                unsafe { std::mem::transmute(*vtbl.add(9)) };
                            unsafe { f(mgr_ptr, target_ptr) }
                        };
                        if sw_hr.is_ok() {
                            result = Some((desktops.len(), plan.target_index, true));
                        }
                    } else {
                        result = Some((desktops.len(), cur_idx, false));
                    }
                }

                for d in desktops {
                    unsafe { release_raw(d) };
                }
            }

            if !cur_desktop.is_null() {
                unsafe { release_raw(cur_desktop) };
            }
            if !desktop_arr.is_null() {
                unsafe { release_raw(desktop_arr) };
            }
            unsafe { release_raw(mgr_ptr) };

            if result.is_some() {
                break;
            }
        }

        unsafe { release_raw(sp_ptr) };
        let _ = HWND(std::ptr::null_mut());
        result
    }

    fn is_foreground_remote_or_vm_client() -> bool {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsWindow,
        };
        use windows::core::PWSTR;

        let mut fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() || !unsafe { IsWindow(Some(fg)) }.as_bool() {
            return false;
        }
        let root = unsafe { GetAncestor(fg, GA_ROOT) };
        if !root.0.is_null() && unsafe { IsWindow(Some(root)) }.as_bool() {
            fg = root;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(fg, Some(&mut pid));
        }
        if pid == 0 {
            return false;
        }
        let Ok(hproc) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return false;
        };
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                hproc,
                PROCESS_NAME_FORMAT(0),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        }
        .is_ok();
        let _ = unsafe { CloseHandle(hproc) };
        if !ok || len == 0 {
            return false;
        }
        let full_path = String::from_utf16_lossy(&buf[..len as usize]);
        let exe_name = std::path::Path::new(&full_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        super::VirtualDesktopController::is_remote_or_vm_process_name(exe_name)
    }

    pub fn send_win_ctrl_arrow_fallback(steps: i32) -> bool {
        use std::time::Duration;
        use windows::Win32::UI::WindowsAndMessaging::{
            ASFW_ANY, AllowSetForegroundWindow, FindWindowW, SetForegroundWindow,
        };
        use windows::core::PCWSTR;

        if steps == 0 {
            return false;
        }
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct KeybdInput {
            w_vk: u16,
            w_scan: u16,
            dw_flags: u32,
            time: u32,
            dw_extra_info: usize,
        }
        #[repr(C)]
        #[derive(Clone, Copy)]
        union InputUnion {
            ki: KeybdInput,
            _pad: [u8; 32],
        }
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct RawInput {
            r#type: u32,
            u: InputUnion,
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SendInput(c_inputs: u32, p_inputs: *const RawInput, cb_size: i32) -> u32;
            fn MapVirtualKeyW(u_code: u32, u_map_type: u32) -> u32;
            fn GetAsyncKeyState(v_key: i32) -> i16;
        }

        const INPUT_KEYBOARD: u32 = 1;
        const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
        const KEYEVENTF_KEYUP: u32 = 0x0002;
        const MAPVK_VK_TO_VSC: u32 = 0;
        const VK_CONTROL: u16 = 0x11;
        const VK_LWIN: u16 = 0x5B;
        const VK_RWIN: u16 = 0x5C;
        const VK_LEFT: u16 = 0x25;
        const VK_RIGHT: u16 = 0x27;

        let arrow = if steps > 0 { VK_RIGHT } else { VK_LEFT };
        let abs_steps = steps.unsigned_abs().clamp(1, 8);

        // 兜底抗 VM/远控键盘劫持：若前台正聚焦 19 款 VM/远控客户端，短暂让渡焦点至宿主机任务栏释放捕获
        if is_foreground_remote_or_vm_client() {
            let class_w: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
            if let Ok(taskbar) = unsafe { FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR::null()) }
                && !taskbar.0.is_null()
            {
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                    let _ = SetForegroundWindow(taskbar);
                }
                std::thread::sleep(Duration::from_millis(18));
            }
        }

        let send_key = |vk: u16, up: bool, extended: bool| -> bool {
            let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
            let flags = (if up { KEYEVENTF_KEYUP } else { 0 })
                | (if extended { KEYEVENTF_EXTENDEDKEY } else { 0 });
            let inp = RawInput {
                r#type: INPUT_KEYBOARD,
                u: InputUnion {
                    ki: KeybdInput {
                        w_vk: vk,
                        w_scan: scan,
                        dw_flags: flags,
                        time: 0,
                        dw_extra_info: 0,
                    },
                },
            };
            unsafe { SendInput(1, &inp, core::mem::size_of::<RawInput>() as i32) == 1 }
        };

        let mut ok = true;
        ok &= send_key(VK_LWIN, false, true);
        ok &= send_key(VK_CONTROL, false, false);
        for i in 0..abs_steps {
            ok &= send_key(arrow, false, true);
            std::thread::sleep(Duration::from_millis(25));
            ok &= send_key(arrow, true, true);
            if i + 1 < abs_steps {
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        std::thread::sleep(Duration::from_millis(35));
        ok &= send_key(VK_CONTROL, true, false);
        ok &= send_key(VK_LWIN, true, true);

        // 120ms 防卡键自愈检测
        std::thread::sleep(Duration::from_millis(120));
        let lwin_down = (unsafe { GetAsyncKeyState(VK_LWIN as i32) } as u16 & 0x8000) != 0;
        let rwin_down = (unsafe { GetAsyncKeyState(VK_RWIN as i32) } as u16 & 0x8000) != 0;
        if lwin_down || rwin_down {
            let _ = send_key(VK_LWIN, true, true);
            let _ = send_key(VK_RWIN, true, true);
        }
        if (unsafe { GetAsyncKeyState(VK_CONTROL as i32) } as u16 & 0x8000) != 0 {
            let _ = send_key(VK_CONTROL, true, false);
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_plan_handles_linear_and_loop_wrap_boundaries() {
        // 单桌面不切
        assert!(!VirtualDesktopController::compute_switch_plan(0, 1, true, true).should_switch);
        // 3 个桌面边界循环
        let next_wrap = VirtualDesktopController::compute_switch_plan(2, 3, true, true);
        assert!(next_wrap.should_switch && next_wrap.wrapped && next_wrap.target_index == 0);
        assert_eq!(next_wrap.key_steps, -2);

        let prev_wrap = VirtualDesktopController::compute_switch_plan(0, 3, false, true);
        assert!(prev_wrap.should_switch && prev_wrap.wrapped && prev_wrap.target_index == 2);
        assert_eq!(prev_wrap.key_steps, 2);

        // 关闭循环时边界不切
        assert!(!VirtualDesktopController::compute_switch_plan(2, 3, true, false).should_switch);
        assert!(!VirtualDesktopController::compute_switch_plan(0, 3, false, false).should_switch);
    }

    #[test]
    fn migration_decision_and_isolated_registry_topology() {
        let g1 = GUID::from_u128(0x11111111_2222_3333_4444_555555555555);
        let g2 = GUID::from_u128(0xAAAAAAAA_BBBB_CCCC_DDDD_EEEEEEEEEEEE);

        let topo = VirtualDesktopTopologySnapshot {
            desktop_ids: vec![g1, g2],
            desktop_names: vec!["Work".to_string(), "Personal".to_string()],
            current_index: 1,
        };
        let dec = VirtualDesktopController::decide_window_desktop_migration(true, false, &topo);
        assert!(dec.should_migrate);
        assert_eq!(dec.target_desktop_id, g2);
        assert_eq!(
            VDM_INTERNAL_CANDIDATES[2].mgr_iid,
            GUID::from_u128(0xB2F925B9_5A0F_4D2E_9F4D_2B1507593C10)
        );

        // 已经在当前桌面或非顶层窗口 -> 不迁移
        assert!(!VirtualDesktopController::decide_window_desktop_migration(true, true, &topo).should_migrate);
        assert!(!VirtualDesktopController::decide_window_desktop_migration(false, false, &topo).should_migrate);

        #[cfg(windows)]
        {
            let test_base = format!(
                r"Software\Tools3000RustTests\VD_{}",
                std::process::id()
            );
            let _ = windows_registry::CURRENT_USER.remove_tree(&test_base);
            let k = windows_registry::CURRENT_USER.create(&test_base).unwrap();
            let mut raw_ids = Vec::with_capacity(32);
            raw_ids.extend_from_slice(&guid_to_le_bytes(&g1));
            raw_ids.extend_from_slice(&guid_to_le_bytes(&g2));
            k.set_bytes("VirtualDesktopIDs", windows_registry::Type::Bytes, &raw_ids)
                .unwrap();
            k.set_bytes(
                "CurrentVirtualDesktop",
                windows_registry::Type::Bytes,
                &guid_to_le_bytes(&g2),
            )
            .unwrap();

            let name_sub = format!(r"{test_base}\Desktops\{}", format_guid_braced(&g2));
            windows_registry::CURRENT_USER
                .create(&name_sub)
                .unwrap()
                .set_string("Name", "SecondDesktop")
                .unwrap();

            let parsed = VirtualDesktopController::query_registry_topology(Some(&test_base));
            assert_eq!(parsed.desktop_ids.len(), 2);
            assert_eq!(parsed.current_index, 1);
            assert_eq!(parsed.desktop_names[1], "SecondDesktop");

            let json = VirtualDesktopController::query_virtual_desktops_json(Some(&test_base));
            assert_eq!(json["count"], json!(2));
            assert_eq!(json["currentIndex"], json!(1));
            assert_eq!(json["desktops"][1]["name"], json!("SecondDesktop"));

            let _ = windows_registry::CURRENT_USER.remove_tree(&test_base);
        }
    }
}
