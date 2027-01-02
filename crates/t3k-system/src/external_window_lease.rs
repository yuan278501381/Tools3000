//! 通用外部窗口状态租约账本 (`external_window_lease`)。
//!
//! 领域定位（Out-of-Process OS State Lease）：
//! - 凡是修改第三方进程窗口 OS 状态的能力（置顶 `WS_EX_TOPMOST`、透明度 `WS_EX_LAYERED/Alpha`、
//!   收纳到托盘 `SW_HIDE` 等），全部统一登记到本通用租约账本并原子落盘；
//! - 每条租约强绑定 `(hwnd, pid, process_creation_time)` 三元组（基于 Win32 `GetProcessTimes`
//!   100ns 创建时间戳），彻底免疫系统关闭窗口后复用 HWND/PID 导致的误伤风险；
//! - 正常退出/关开关时按租约表精准释放，异常崩溃或热升级重启后凭持久化账本自动接管（恢复高亮边框）
//!   或安全还原，彻底消灭「隐形幽灵置顶窗」「失踪隐藏窗」「残留半透明窗」。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use t3k_logging::t3k_warn;

use crate::fs_atomic::atomic_write_str;

/// 外部窗口状态租约文件名（统一存放于数据目录 / 窗口管理配置目录）。
pub const EXTERNAL_WINDOW_LEASE_FILENAME: &str = "external_window_leases.json";
const LEASE_SCHEMA_VERSION: u32 = 1;

/// 对外部进程窗口施加的 OS 状态变更类型（遵循 OCP 可横向扩展新变更种类）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalWindowMutationKind {
    AlwaysOnTop,
    Opacity,
    MinimizeToTray,
}

/// 单条外部窗口 OS 状态租约记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalWindowLeaseRecord {
    pub hwnd: usize,
    pub pid: u32,
    /// 目标进程创建时间（Win32 `FILETIME` 100ns 刻度，0 表示非 Windows/测试环境省略时间校验）。
    pub process_creation_time: u64,
    pub kind: ExternalWindowMutationKind,
    /// 由本软件额外附加的扩展样式位（例如为透明度附加的 `WS_EX_LAYERED`），还原时仅剥离自身附加位。
    #[serde(default)]
    pub added_ex_style: u32,
    #[serde(default)]
    pub title_hint: String,
    #[serde(default)]
    pub process_name: String,
    #[serde(default)]
    pub acquired_at_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LeaseFilePayload {
    schema_version: u32,
    #[serde(default)]
    leases: Vec<ExternalWindowLeaseRecord>,
}

/// 持久化外部窗口状态租约账本。
#[derive(Debug, Clone)]
pub struct ExternalWindowLeaseStore {
    path: PathBuf,
    leases: Vec<ExternalWindowLeaseRecord>,
}

impl ExternalWindowLeaseStore {
    /// 打开或加载指定路径的租约账本；文件不存在或损坏时安全回退为空表而不阻塞启动。
    pub fn open(path: PathBuf) -> Self {
        let leases = if path.is_file() {
            match fs::read_to_string(&path) {
                Ok(raw) => match serde_json::from_str::<LeaseFilePayload>(&raw) {
                    Ok(parsed) => parsed.leases,
                    Err(e) => {
                        t3k_warn!(
                            "external_window_lease parse failed ({}): {e}",
                            path.display()
                        );
                        Vec::new()
                    }
                },
                Err(_) => Vec::new(),
            }
        } else {
            Vec::new()
        };
        Self { path, leases }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn len(&self) -> usize {
        self.leases.len()
    }

    pub fn is_empty(&self) -> bool {
        self.leases.is_empty()
    }

    pub fn all_leases(&self) -> &[ExternalWindowLeaseRecord] {
        &self.leases
    }

    pub fn list_by_kind(&self, kind: &ExternalWindowMutationKind) -> Vec<ExternalWindowLeaseRecord> {
        self.leases
            .iter()
            .filter(|rec| &rec.kind == kind)
            .cloned()
            .collect()
    }

    pub fn contains(&self, hwnd: usize, kind: &ExternalWindowMutationKind) -> bool {
        self.leases
            .iter()
            .any(|rec| rec.hwnd == hwnd && &rec.kind == kind)
    }

    /// 登记或更新指定 `(hwnd, kind)` 的租约并原子落盘。
    pub fn upsert(&mut self, mut record: ExternalWindowLeaseRecord) {
        if record.hwnd == 0 {
            return;
        }
        if record.acquired_at_ms == 0 {
            record.acquired_at_ms = now_unix_ms();
        }
        if let Some(slot) = self
            .leases
            .iter_mut()
            .find(|r| r.hwnd == record.hwnd && r.kind == record.kind)
        {
            *slot = record;
        } else {
            self.leases.push(record);
        }
        self.persist_best_effort();
    }

    /// 释放指定 `(hwnd, kind)` 的租约并原子落盘。
    pub fn remove(
        &mut self,
        hwnd: usize,
        kind: &ExternalWindowMutationKind,
    ) -> Option<ExternalWindowLeaseRecord> {
        let pos = self
            .leases
            .iter()
            .position(|r| r.hwnd == hwnd && &r.kind == kind)?;
        let removed = self.leases.remove(pos);
        self.persist_best_effort();
        Some(removed)
    }

    /// 取出并清空某类全部租约（用于关闭功能、退出清理或一键逃生舱还原）。
    pub fn take_all_by_kind(
        &mut self,
        kind: &ExternalWindowMutationKind,
    ) -> Vec<ExternalWindowLeaseRecord> {
        let mut taken = Vec::new();
        let mut kept = Vec::with_capacity(self.leases.len());
        for rec in self.leases.drain(..) {
            if &rec.kind == kind {
                taken.push(rec);
            } else {
                kept.push(rec);
            }
        }
        self.leases = kept;
        if !taken.is_empty() {
            self.persist_best_effort();
        }
        taken
    }

    /// 按存活校验回调修剪已失效/被系统复用的句柄记录，返回仍存活的同类型租约列表。
    pub fn prune_dead_by_kind(
        &mut self,
        kind: &ExternalWindowMutationKind,
        is_alive: impl Fn(&ExternalWindowLeaseRecord) -> bool,
    ) -> Vec<ExternalWindowLeaseRecord> {
        let before = self.leases.len();
        let mut live_matching = Vec::new();
        self.leases.retain(|rec| {
            if &rec.kind != kind {
                return true;
            }
            if is_alive(rec) {
                live_matching.push(rec.clone());
                true
            } else {
                false
            }
        });
        if self.leases.len() != before {
            self.persist_best_effort();
        }
        live_matching
    }

    fn persist_best_effort(&self) {
        if self.leases.is_empty() {
            if self.path.is_file() {
                let _ = fs::remove_file(&self.path);
            }
            return;
        }
        let payload = LeaseFilePayload {
            schema_version: LEASE_SCHEMA_VERSION,
            leases: self.leases.clone(),
        };
        if let Ok(json) = serde_json::to_string_pretty(&payload)
            && let Err(e) = atomic_write_str(&self.path, &json)
        {
            t3k_warn!(
                "external_window_lease persist failed ({}): {e}",
                self.path.display()
            );
        }
    }
}

/// 线程安全共享外部窗口状态租约账本句柄（单一事实源 SSOT）。
///
/// 多个功能管理器（AlwaysOnTop / Opacity / MinimizeToTray）共享同一实例，
/// 彻底杜绝多实例各自写盘互相覆盖不同类型租约的竞态。
#[derive(Debug, Clone)]
pub struct SharedExternalWindowLeaseStore {
    inner: Arc<Mutex<ExternalWindowLeaseStore>>,
}

impl SharedExternalWindowLeaseStore {
    pub fn open(path: PathBuf) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ExternalWindowLeaseStore::open(path))),
        }
    }

    pub fn upsert(&self, record: ExternalWindowLeaseRecord) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.upsert(record);
        }
    }

    pub fn remove(
        &self,
        hwnd: usize,
        kind: &ExternalWindowMutationKind,
    ) -> Option<ExternalWindowLeaseRecord> {
        self.inner
            .lock()
            .ok()
            .and_then(|mut guard| guard.remove(hwnd, kind))
    }

    pub fn take_all_by_kind(
        &self,
        kind: &ExternalWindowMutationKind,
    ) -> Vec<ExternalWindowLeaseRecord> {
        self.inner
            .lock()
            .ok()
            .map(|mut guard| guard.take_all_by_kind(kind))
            .unwrap_or_default()
    }

    pub fn prune_dead_by_kind(
        &self,
        kind: &ExternalWindowMutationKind,
        is_alive: impl Fn(&ExternalWindowLeaseRecord) -> bool,
    ) -> Vec<ExternalWindowLeaseRecord> {
        self.inner
            .lock()
            .ok()
            .map(|mut guard| guard.prune_dead_by_kind(kind, is_alive))
            .unwrap_or_default()
    }

    pub fn contains(&self, hwnd: usize, kind: &ExternalWindowMutationKind) -> bool {
        self.inner
            .lock()
            .ok()
            .map(|guard| guard.contains(hwnd, kind))
            .unwrap_or(false)
    }

    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .ok()
            .map(|guard| guard.len())
            .unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[inline]
fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 进程身份快照（用于精确绑定租约并免疫 HWND/PID 复用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HwndProcessIdentity {
    pub pid: u32,
    pub process_creation_time: u64,
}

#[cfg(windows)]
mod win_os {
    use super::HwndProcessIdentity;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{COLORREF, CloseHandle, FILETIME, HWND};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, GetWindowThreadProcessId, HWND_NOTOPMOST, IsWindow,
        LWA_ALPHA, SW_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetLayeredWindowAttributes,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_LAYERED, WS_EX_TOPMOST,
    };

    #[inline]
    fn filetime_to_u64(ft: FILETIME) -> u64 {
        ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
    }

    fn query_process_creation_time(pid: u32) -> u64 {
        if pid == 0 {
            return 0;
        }
        unsafe {
            let Ok(hproc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return 0;
            };
            let mut created = FILETIME::default();
            let mut exited = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            let ok = GetProcessTimes(
                hproc,
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
            .is_ok();
            let _ = CloseHandle(hproc);
            if ok {
                filetime_to_u64(created)
            } else {
                0
            }
        }
    }

    pub fn capture_hwnd_process_identity(hwnd_raw: usize) -> Option<HwndProcessIdentity> {
        if hwnd_raw == 0 {
            return None;
        }
        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                return None;
            }
            let mut pid = 0u32;
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return None;
            }
            let creation = query_process_creation_time(pid);
            Some(HwndProcessIdentity {
                pid,
                process_creation_time: creation,
            })
        }
    }

    pub fn is_hwnd_process_identity_alive(
        hwnd_raw: usize,
        expected_pid: u32,
        expected_creation_time: u64,
    ) -> bool {
        let Some(live) = capture_hwnd_process_identity(hwnd_raw) else {
            return false;
        };
        if expected_pid != 0 && live.pid != expected_pid {
            return false;
        }
        if expected_creation_time != 0
            && live.process_creation_time != 0
            && live.process_creation_time != expected_creation_time
        {
            return false;
        }
        true
    }

    pub fn is_hwnd_currently_topmost(hwnd_raw: usize) -> bool {
        if hwnd_raw == 0 {
            return false;
        }
        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                return false;
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            (ex & WS_EX_TOPMOST.0) != 0
        }
    }

    pub fn safe_release_external_topmost_hwnd(
        hwnd_raw: usize,
        expected_pid: u32,
        expected_creation_time: u64,
    ) -> bool {
        if !is_hwnd_process_identity_alive(hwnd_raw, expected_pid, expected_creation_time) {
            return false;
        }
        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            let ex_before = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if (ex_before & WS_EX_TOPMOST.0) == 0 {
                return false;
            }
            let ok = SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .is_ok();
            let ex_after = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            ok && (ex_after & WS_EX_TOPMOST.0) == 0
        }
    }

    pub fn safe_restore_external_opacity_hwnd(
        hwnd_raw: usize,
        expected_pid: u32,
        expected_creation_time: u64,
        added_layered_style: bool,
    ) -> bool {
        if !is_hwnd_process_identity_alive(hwnd_raw, expected_pid, expected_creation_time) {
            return false;
        }
        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if (ex & WS_EX_LAYERED.0) == 0 {
                return false;
            }
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            if added_layered_style {
                let _ = SetWindowLongPtrW(
                    hwnd,
                    GWL_EXSTYLE,
                    (ex & !WS_EX_LAYERED.0) as isize,
                );
            }
            true
        }
    }

    pub fn safe_restore_external_hidden_hwnd(
        hwnd_raw: usize,
        expected_pid: u32,
        expected_creation_time: u64,
    ) -> bool {
        if !is_hwnd_process_identity_alive(hwnd_raw, expected_pid, expected_creation_time) {
            return false;
        }
        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        true
    }
}

#[cfg(not(windows))]
mod win_os {
    use super::HwndProcessIdentity;

    pub fn capture_hwnd_process_identity(_hwnd_raw: usize) -> Option<HwndProcessIdentity> {
        None
    }

    pub fn is_hwnd_process_identity_alive(
        _hwnd_raw: usize,
        _expected_pid: u32,
        _expected_creation_time: u64,
    ) -> bool {
        false
    }

    pub fn is_hwnd_currently_topmost(_hwnd_raw: usize) -> bool {
        false
    }

    pub fn safe_release_external_topmost_hwnd(
        _hwnd_raw: usize,
        _expected_pid: u32,
        _expected_creation_time: u64,
    ) -> bool {
        false
    }

    pub fn safe_restore_external_opacity_hwnd(
        _hwnd_raw: usize,
        _expected_pid: u32,
        _expected_creation_time: u64,
        _added_layered_style: bool,
    ) -> bool {
        false
    }

    pub fn safe_restore_external_hidden_hwnd(
        _hwnd_raw: usize,
        _expected_pid: u32,
        _expected_creation_time: u64,
    ) -> bool {
        false
    }
}

pub use win_os::{
    capture_hwnd_process_identity, is_hwnd_currently_topmost, is_hwnd_process_identity_alive,
    safe_release_external_topmost_hwnd, safe_restore_external_hidden_hwnd,
    safe_restore_external_opacity_hwnd,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_lease_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "t3k_ext_lease_{tag}_{}_{}",
            std::process::id(),
            now_unix_ms()
        ));
        let _ = fs::create_dir_all(&dir);
        dir.join(EXTERNAL_WINDOW_LEASE_FILENAME)
    }

    #[test]
    fn lease_store_roundtrips_upserts_prunes_and_removes_file_when_empty() {
        let path = unique_lease_path("roundtrip");
        let dir = path.parent().unwrap().to_path_buf();

        let mut store = ExternalWindowLeaseStore::open(path.clone());
        assert!(store.is_empty());

        store.upsert(ExternalWindowLeaseRecord {
            hwnd: 0x605C2,
            pid: 17700,
            process_creation_time: 133_900_000_000_000_000,
            kind: ExternalWindowMutationKind::AlwaysOnTop,
            added_ex_style: 0x0000_0008,
            title_hint: "Chrome".to_string(),
            process_name: "chrome.exe".to_string(),
            acquired_at_ms: 1000,
        });
        store.upsert(ExternalWindowLeaseRecord {
            hwnd: 0x99999,
            pid: 22222,
            process_creation_time: 133_900_000_000_000_111,
            kind: ExternalWindowMutationKind::Opacity,
            added_ex_style: 0x0008_0000,
            title_hint: "Editor".to_string(),
            process_name: "Code.exe".to_string(),
            acquired_at_ms: 1001,
        });
        assert!(path.is_file());

        // 重启重新加载必须 100% 还原两条不同类型租约
        let mut reopened = ExternalWindowLeaseStore::open(path.clone());
        assert_eq!(reopened.len(), 2);
        assert!(reopened.contains(0x605C2, &ExternalWindowMutationKind::AlwaysOnTop));
        assert!(reopened.contains(0x99999, &ExternalWindowMutationKind::Opacity));

        // 模拟重启后按进程身份修剪：仅 0x605C2 存活，Opacity 记录不受影响
        let live_aot = reopened
            .prune_dead_by_kind(&ExternalWindowMutationKind::AlwaysOnTop, |r| r.hwnd == 0x605C2);
        assert_eq!(live_aot.len(), 1);
        assert_eq!(live_aot[0].pid, 17700);
        assert_eq!(reopened.len(), 2);

        // 释放全部租约后自动清理空文件不留磁盘垃圾
        assert_eq!(
            reopened
                .take_all_by_kind(&ExternalWindowMutationKind::AlwaysOnTop)
                .len(),
            1
        );
        assert!(reopened.remove(0x99999, &ExternalWindowMutationKind::Opacity).is_some());
        assert!(reopened.is_empty());
        assert!(!path.exists(), "empty lease store should unlink stale file");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lease_store_recovers_cleanly_from_corrupted_json() {
        let path = unique_lease_path("corrupt");
        let dir = path.parent().unwrap().to_path_buf();
        fs::write(&path, b"{not-valid-json").unwrap();

        let store = ExternalWindowLeaseStore::open(path.clone());
        assert!(store.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn win32_safe_release_external_topmost_verifies_process_identity_and_unpins_real_hwnd() {
        use std::ffi::c_void;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        };
        use windows::core::PCWSTR;

        let cls: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                64,
                64,
                None,
                None,
                None,
                None,
            )
        }
        .expect("create lease test hwnd");
        struct Cleanup(HWND);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let _guard = Cleanup(hwnd);

        let raw = hwnd.0 as usize;
        let ident = capture_hwnd_process_identity(raw).expect("capture identity");
        assert_eq!(ident.pid, std::process::id());
        assert!(ident.process_creation_time > 0);
        assert!(is_hwnd_currently_topmost(raw));

        // 1. 伪造不匹配的 PID 或创建时间必须拒绝释放（防 HWND 复用误伤）
        assert!(!safe_release_external_topmost_hwnd(
            raw,
            ident.pid.wrapping_add(1),
            ident.process_creation_time
        ));
        assert!(!safe_release_external_topmost_hwnd(
            raw,
            ident.pid,
            ident.process_creation_time.wrapping_add(1)
        ));
        assert!(is_hwnd_currently_topmost(raw));

        // 2. 真实匹配的 (hwnd, pid, creation_time) 精准解除 WS_EX_TOPMOST
        assert!(safe_release_external_topmost_hwnd(
            raw,
            ident.pid,
            ident.process_creation_time
        ));
        assert!(!is_hwnd_currently_topmost(raw));
        let _ = HWND(raw as *mut c_void);
    }

    #[test]
    fn shared_lease_store_preserves_distinct_mutation_kinds_without_clobbering() {
        let dir = std::env::temp_dir().join(format!(
            "t3k_shared_lease_test_{}_{}",
            std::process::id(),
            now_unix_ms()
        ));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join(EXTERNAL_WINDOW_LEASE_FILENAME);

        let aot_handle = SharedExternalWindowLeaseStore::open(path.clone());
        let opacity_handle = aot_handle.clone();
        let tray_handle = aot_handle.clone();

        aot_handle.upsert(ExternalWindowLeaseRecord {
            hwnd: 0x1111,
            pid: 100,
            process_creation_time: 1000,
            kind: ExternalWindowMutationKind::AlwaysOnTop,
            added_ex_style: 0x8,
            title_hint: "Chrome".into(),
            process_name: "chrome.exe".into(),
            acquired_at_ms: 1,
        });
        opacity_handle.upsert(ExternalWindowLeaseRecord {
            hwnd: 0x2222,
            pid: 200,
            process_creation_time: 2000,
            kind: ExternalWindowMutationKind::Opacity,
            added_ex_style: 0x80000,
            title_hint: "Notepad".into(),
            process_name: "notepad.exe".into(),
            acquired_at_ms: 2,
        });
        tray_handle.upsert(ExternalWindowLeaseRecord {
            hwnd: 0x3333,
            pid: 300,
            process_creation_time: 3000,
            kind: ExternalWindowMutationKind::MinimizeToTray,
            added_ex_style: 0,
            title_hint: "WeChat".into(),
            process_name: "WeChat.exe".into(),
            acquired_at_ms: 3,
        });

        assert_eq!(aot_handle.len(), 3);
        let taken_opacity = opacity_handle.take_all_by_kind(&ExternalWindowMutationKind::Opacity);
        assert_eq!(taken_opacity.len(), 1);
        assert_eq!(aot_handle.len(), 2);

        let reloaded = ExternalWindowLeaseStore::open(path.clone());
        assert!(reloaded.contains(0x1111, &ExternalWindowMutationKind::AlwaysOnTop));
        assert!(!reloaded.contains(0x2222, &ExternalWindowMutationKind::Opacity));
        assert!(reloaded.contains(0x3333, &ExternalWindowMutationKind::MinimizeToTray));

        let _ = fs::remove_dir_all(&dir);
    }
}
