//! P1 跨进程视觉会话单一事实源账本 (`pin_session_ssot.rs` — `OverlaySessionLedger`)。
//!
//! 职责边界（对齐 SPEC §2.4 与 Rule-R8）：
//! 1. 内存 SSOT + 节流原子镜像至 `data_dir/overlay_session_ssot.json`；
//! 2. 由 P1 持有全部活跃 `PinWindow` 的原始未压缩 BGRA `CreateFileMappingW` 共享内存句柄
//!    (`Local\<ns>_PinShm_<pid>_<pinId>` + `FrameShmHeader`)，供 P3 崩溃重启 `<= 50 ms` 只读映射
//!    (`FILE_MAP_READ`) 零磁盘解码原地无感重建；
//! 3. 直接托管 `tray_minimized_hwnds`（外部窗口 `SW_HIDE` 最小化至托盘记录），无论 P3 是否崩溃
//!    均可在 P1 托盘恢复，且 P1 正常/异常退场清理前自动执行 `ShowWindow(hwnd, SW_RESTORE)` 兜底；
//! 4. 实时追踪置顶窗 (`always_on_top_hwnds`) 与辅助浮层 (`Spotlight`/`CinemaZoom`/`Keycast`/`RecordingIndicator`)。

use std::collections::{BTreeMap, HashMap};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_ipc::{FrameShmHeader, HostEnvelope, SharedMemoryMapping, pin_shm_name};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::fs_atomic::atomic_write_str;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{IsWindow, SW_RESTORE, ShowWindow};

const SSOT_MIRROR_FILENAME: &str = "overlay_session_ssot.json";
const DEFAULT_MIRROR_THROTTLE_MS: u64 = 500;
/// P3 崩溃 50ms 原地重建账本下发指令方法名（与 `t3k-overlay-host::ipc_client` 1:1 对齐）。
pub const RESTORE_LEDGER_METHOD: &str = "overlay.restoreLedger";

/// 矩形几何坐标（物理像素）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// 单个贴图窗口元数据快照（P1 SSOT + 供 P3 `overlay.restoreLedger` 原地重建）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinSessionRecord {
    pub pin_id: u64,
    pub rect: LedgerRect,
    pub dpi: u32,
    pub opacity: f32,
    pub zoom_scale: f32,
    pub collapsed: bool,
    pub locked: bool,
    pub click_through: bool,
    pub group_id: String,
    pub note_text: String,
    pub shm_mapping_name: String,
    pub sidecar_key: String,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub color_profile_crc: u32,
    #[serde(default)]
    pub rotation_deg: i32,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    #[serde(default)]
    pub grayscale: bool,
    #[serde(default)]
    pub inverted: bool,
    #[serde(default)]
    pub translate_mode: String,
    #[serde(default)]
    pub translate_target_lang: String,
    #[serde(default)]
    pub clipboard_item_id: u64,
    #[serde(default)]
    pub content_hash: String,
}

impl Default for PinSessionRecord {
    fn default() -> Self {
        Self {
            pin_id: 0,
            rect: LedgerRect::default(),
            dpi: 96,
            opacity: 1.0,
            zoom_scale: 1.0,
            collapsed: false,
            locked: false,
            click_through: false,
            group_id: String::new(),
            note_text: String::new(),
            shm_mapping_name: String::new(),
            sidecar_key: String::new(),
            width: 0,
            height: 0,
            stride: 0,
            color_profile_crc: 0,
            rotation_deg: 0,
            flip_h: false,
            flip_v: false,
            grayscale: false,
            inverted: false,
            translate_mode: String::new(),
            translate_target_lang: String::new(),
            clipboard_item_id: 0,
            content_hash: String::new(),
        }
    }
}

/// 置顶外部窗口记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlwaysOnTopRecord {
    pub hwnd: usize,
    pub opacity: f32,
    pub title: String,
}

/// 托盘最小化外部窗口记录（由 P1 直接托管兜底）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayMinimizedRecord {
    pub hwnd: usize,
    pub title: String,
    pub exe_name: String,
    pub minimized_at_ms: u64,
}

/// 活跃辅助浮层状态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuxiliaryOverlayState {
    pub spotlight_active: bool,
    pub cinema_zoom_active: bool,
    pub keycast_active: bool,
    pub recording_indicator_active: bool,
}

/// 可序列化磁盘镜像快照。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayLedgerSnapshot {
    pub pins: Vec<PinSessionRecord>,
    pub always_on_top_hwnds: Vec<AlwaysOnTopRecord>,
    pub tray_minimized_hwnds: Vec<TrayMinimizedRecord>,
    pub auxiliary_overlays: AuxiliaryOverlayState,
}

/// 依赖倒置外部窗口恢复后端（生产走 Win32 `IsWindow` + `ShowWindow(SW_RESTORE)`，单测可注入模拟记录）。
pub trait WindowRestoreBackend: Send + Sync {
    fn restore_hwnd(&self, hwnd: usize) -> bool;
}

#[derive(Debug, Default)]
pub struct Win32WindowRestoreBackend;

impl WindowRestoreBackend for Win32WindowRestoreBackend {
    fn restore_hwnd(&self, hwnd: usize) -> bool {
        if hwnd == 0 {
            return false;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        unsafe {
            if !IsWindow(Some(h)).as_bool() {
                return false;
            }
            let _ = ShowWindow(h, SW_RESTORE);
        }
        true
    }
}

struct LedgerInner {
    namespace_prefix: String,
    host_pid: u32,
    mirror_path: Option<PathBuf>,
    mirror_throttle_ms: u64,
    last_mirror_ms: u64,
    dirty: bool,
    pins: BTreeMap<u64, PinSessionRecord>,
    pin_shm_handles: HashMap<u64, SharedMemoryMapping>,
    always_on_top: BTreeMap<usize, AlwaysOnTopRecord>,
    tray_minimized: BTreeMap<usize, TrayMinimizedRecord>,
    auxiliary: AuxiliaryOverlayState,
}

/// P1 视觉会话账本：托管 BGRA 共享内存句柄、贴图/置顶 SSOT 与托盘最小化窗口自动恢复兜底。
pub struct OverlaySessionLedger {
    restorer: Arc<dyn WindowRestoreBackend>,
    inner: Mutex<LedgerInner>,
}

impl OverlaySessionLedger {
    /// 构造生产账本实例（`probe_mode = true` 或无 `data_dir` 时不写磁盘镜像）。
    pub fn new(
        namespace_prefix: impl Into<String>,
        host_pid: u32,
        data_dir: Option<&Path>,
        probe_mode: bool,
    ) -> Self {
        Self::with_restorer(
            namespace_prefix,
            host_pid,
            data_dir,
            probe_mode,
            Arc::new(Win32WindowRestoreBackend),
        )
    }

    /// 依赖注入构造器（便于 100% 离线验证 `tray_minimized_hwnds` 自动 `SW_RESTORE` 兜底）。
    pub fn with_restorer(
        namespace_prefix: impl Into<String>,
        host_pid: u32,
        data_dir: Option<&Path>,
        probe_mode: bool,
        restorer: Arc<dyn WindowRestoreBackend>,
    ) -> Self {
        let mirror_path = if probe_mode {
            None
        } else {
            data_dir.map(|d| d.join(SSOT_MIRROR_FILENAME))
        };
        Self {
            restorer,
            inner: Mutex::new(LedgerInner {
                namespace_prefix: namespace_prefix.into(),
                host_pid,
                mirror_path,
                mirror_throttle_ms: DEFAULT_MIRROR_THROTTLE_MS,
                last_mirror_ms: 0,
                dirty: false,
                pins: BTreeMap::new(),
                pin_shm_handles: HashMap::new(),
                always_on_top: BTreeMap::new(),
                tray_minimized: BTreeMap::new(),
                auxiliary: AuxiliaryOverlayState::default(),
            }),
        }
    }

    /// 创建或更新贴图并由 P1 持有原始未压缩 BGRA `CreateFileMappingW` 共享内存句柄。
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_pin_with_bgra(
        &self,
        mut record: PinSessionRecord,
        bgra_pixels: &[u8],
        now_ms: u64,
    ) -> Result<String, String> {
        if record.width == 0 || record.height == 0 {
            return Err("pin BGRA dimensions must be > 0".to_string());
        }
        let min_stride = record.width.saturating_mul(4);
        let stride = record.stride.max(min_stride);
        let expected_bytes = (stride as usize).saturating_mul(record.height as usize);
        if bgra_pixels.len() < expected_bytes {
            return Err(format!(
                "pin BGRA buffer too small: got {} < expected {}",
                bgra_pixels.len(),
                expected_bytes
            ));
        }

        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let mapping_name = if record.shm_mapping_name.is_empty() {
            pin_shm_name(&g.namespace_prefix, g.host_pid, record.pin_id)
        } else {
            record.shm_mapping_name.clone()
        };
        let total_bytes = size_of::<FrameShmHeader>().saturating_add(expected_bytes);

        let mut mapping = SharedMemoryMapping::create_named_rw(&mapping_name, total_bytes)?;
        let base_ptr = mapping
            .as_mut_ptr()
            .ok_or_else(|| "pin SHM mapping is not writable".to_string())?;

        unsafe {
            let hdr = &mut *(base_ptr as *mut FrameShmHeader);
            let dpi = if record.dpi == 0 { 96 } else { record.dpi };
            hdr.init_bgra(
                record.width,
                record.height,
                stride,
                dpi,
                dpi,
                record.color_profile_crc,
            );
            let dst = base_ptr.add(size_of::<FrameShmHeader>());
            std::ptr::copy_nonoverlapping(bgra_pixels.as_ptr(), dst, expected_bytes);
        }

        record.stride = stride;
        record.shm_mapping_name = mapping_name.clone();
        g.pin_shm_handles.insert(record.pin_id, mapping);
        g.pins.insert(record.pin_id, record);
        g.dirty = true;
        Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        Ok(mapping_name)
    }

    /// 仅更新贴图几何/状态元数据（保留 P1 持有的原始 BGRA 共享内存句柄不变）。
    pub fn update_pin_metadata(&self, record: PinSessionRecord, now_ms: u64) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let existed = g.pins.contains_key(&record.pin_id);
        let mut merged = record;
        if merged.shm_mapping_name.is_empty()
            && let Some(prev) = g.pins.get(&merged.pin_id)
        {
            merged.shm_mapping_name = prev.shm_mapping_name.clone();
        }
        g.pins.insert(merged.pin_id, merged);
        g.dirty = true;
        Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        existed
    }

    /// 移除贴图并释放 P1 持有的对应 BGRA 共享内存句柄。
    pub fn remove_pin(&self, pin_id: u64, now_ms: u64) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let removed = g.pins.remove(&pin_id).is_some();
        g.pin_shm_handles.remove(&pin_id);
        if removed {
            g.dirty = true;
            Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        }
        removed
    }

    /// 校验 P1 是否仍持有指定贴图的未压缩 BGRA 共享内存句柄。
    pub fn is_pin_shm_alive(&self, pin_id: u64) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pin_shm_handles
            .contains_key(&pin_id)
    }

    /// 登记或移除置顶窗口。
    pub fn set_always_on_top(&self, record: AlwaysOnTopRecord, enabled: bool, now_ms: u64) {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if enabled {
            g.always_on_top.insert(record.hwnd, record);
        } else {
            g.always_on_top.remove(&record.hwnd);
        }
        g.dirty = true;
        Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
    }

    /// 更新辅助浮层活跃态（`Spotlight` / `CinemaZoom` / `Keycast` / `RecordingIndicator`）。
    pub fn set_auxiliary_state(&self, state: AuxiliaryOverlayState, now_ms: u64) {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if g.auxiliary != state {
            g.auxiliary = state;
            g.dirty = true;
            Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        }
    }

    /// P1 直接托管被 `SW_HIDE` 最小化至托盘的外部窗口句柄。
    pub fn register_tray_minimized_hwnd(&self, record: TrayMinimizedRecord, now_ms: u64) {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.tray_minimized.insert(record.hwnd, record);
        g.dirty = true;
        Self::maybe_flush_mirror_locked(&mut g, now_ms, true);
    }

    /// 从 P1 托盘恢复单个已隐藏外部窗口 (`ShowWindow(hwnd, SW_RESTORE)`)。
    pub fn restore_tray_minimized_hwnd(&self, hwnd: usize, now_ms: u64) -> bool {
        let removed = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let rec = g.tray_minimized.remove(&hwnd);
            if rec.is_some() {
                g.dirty = true;
                Self::maybe_flush_mirror_locked(&mut g, now_ms, true);
            }
            rec
        };
        if removed.is_some() {
            return self.restorer.restore_hwnd(hwnd);
        }
        false
    }

    /// 恢复全部托盘最小化外部窗口（用于用户点选“恢复全部托盘窗口”与 P1 退场兜底）。
    pub fn restore_all_tray_minimized_hwnds(&self) -> usize {
        let hwnds: Vec<usize> = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let list: Vec<usize> = g.tray_minimized.keys().copied().collect();
            if !list.is_empty() {
                g.tray_minimized.clear();
                g.dirty = true;
                Self::maybe_flush_mirror_locked(&mut g, 0, true);
            }
            list
        };
        let mut restored = 0usize;
        for hwnd in hwnds {
            if self.restorer.restore_hwnd(hwnd) {
                restored += 1;
            }
        }
        if restored > 0 {
            t3k_info!("已自动 SW_RESTORE 兜底恢复 {restored} 个托盘最小化外部窗口");
        }
        restored
    }

    /// 活跃粘性组件总数（活跃贴图 + 置顶窗 + 录屏指示窗），用于判定 P3 崩溃是否需立即无感重建。
    pub fn active_sticky_count(&self) -> usize {
        let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.pins.len()
            + g.always_on_top.len()
            + usize::from(g.auxiliary.recording_indicator_active)
    }

    /// 若存在活跃贴图/置顶/录屏指示窗，返回 `true`（P3 异常退出后必须 `<= 50 ms` 绕过闲置延迟立即重拉）。
    pub fn should_fast_relaunch_overlay(&self) -> bool {
        self.active_sticky_count() > 0
    }

    /// 导出完整账本只读快照。
    pub fn snapshot(&self) -> OverlayLedgerSnapshot {
        let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        OverlayLedgerSnapshot {
            pins: g.pins.values().cloned().collect(),
            always_on_top_hwnds: g.always_on_top.values().cloned().collect(),
            tray_minimized_hwnds: g.tray_minimized.values().cloned().collect(),
            auxiliary_overlays: g.auxiliary,
        }
    }

    /// 构造发送给重建后 P3 (`Tools3000_Overlay.exe`) 的 `overlay.restoreLedger` 批量重建载荷。
    pub fn build_restore_ledger_payload(&self) -> Value {
        let snap = self.snapshot();
        json!({
            "zeroDiskDecode": true,
            "pins": snap.pins,
            "alwaysOnTopHwnds": snap.always_on_top_hwnds,
            "auxiliaryOverlays": snap.auxiliary_overlays,
        })
    }

    /// 构造可直接通过 P1<->P3 双工管道下发的 `overlay.restoreLedger` 控制信封。
    pub fn build_restore_ledger_envelope(&self) -> HostEnvelope {
        HostEnvelope::cmd("overlay", RESTORE_LEDGER_METHOD, self.build_restore_ledger_payload())
    }

    /// 强制刷盘 `data_dir/overlay_session_ssot.json`。
    pub fn force_flush_mirror(&self, now_ms: u64) {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        Self::maybe_flush_mirror_locked(&mut g, now_ms, true);
    }

    fn maybe_flush_mirror_locked(g: &mut LedgerInner, now_ms: u64, force: bool) {
        let Some(ref path) = g.mirror_path else {
            return;
        };
        if !g.dirty && !force {
            return;
        }
        if !force
            && g.last_mirror_ms != 0
            && now_ms.saturating_sub(g.last_mirror_ms) < g.mirror_throttle_ms
        {
            return;
        }
        let snap = OverlayLedgerSnapshot {
            pins: g.pins.values().cloned().collect(),
            always_on_top_hwnds: g.always_on_top.values().cloned().collect(),
            tray_minimized_hwnds: g.tray_minimized.values().cloned().collect(),
            auxiliary_overlays: g.auxiliary,
        };
        if let Ok(text) = serde_json::to_string_pretty(&snap) {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(err) = atomic_write_str(path, &text) {
                t3k_warn!("写入 overlay_session_ssot.json 镜像失败: {err}");
            } else {
                g.dirty = false;
                g.last_mirror_ms = now_ms;
            }
        }
    }
}

impl Drop for OverlaySessionLedger {
    fn drop(&mut self) {
        let _ = self.restore_all_tray_minimized_hwnds();
        self.force_flush_mirror(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockRestorer {
        restored: Mutex<Vec<usize>>,
    }

    impl MockRestorer {
        fn new() -> Self {
            Self {
                restored: Mutex::new(Vec::new()),
            }
        }
    }

    impl WindowRestoreBackend for MockRestorer {
        fn restore_hwnd(&self, hwnd: usize) -> bool {
            self.restored.lock().unwrap().push(hwnd);
            true
        }
    }

    #[test]
    fn holds_uncompressed_bgra_shm_and_mirrors_ssot_for_fast_overlay_rebuild() {
        let dir = std::env::temp_dir().join(format!("t3k_pin_ssot_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let ns = format!("T3kPinSsot_{}", std::process::id());
        let restorer = Arc::new(MockRestorer::new());
        let ledger = OverlaySessionLedger::with_restorer(
            &ns,
            std::process::id(),
            Some(&dir),
            false,
            restorer.clone(),
        );

        let pixels = vec![0xAAu8; 4 * 2 * 4]; // 4x2 BGRA
        let shm_name = ledger
            .upsert_pin_with_bgra(
                PinSessionRecord {
                    pin_id: 42,
                    rect: LedgerRect {
                        x: 100,
                        y: 200,
                        width: 4,
                        height: 2,
                    },
                    dpi: 144,
                    opacity: 1.0,
                    zoom_scale: 1.0,
                    collapsed: false,
                    locked: false,
                    click_through: false,
                    group_id: "g1".to_string(),
                    note_text: "hello".to_string(),
                    shm_mapping_name: String::new(),
                    sidecar_key: "sc_42".to_string(),
                    width: 4,
                    height: 2,
                    stride: 16,
                    color_profile_crc: 0xDEAD_BEEF,
                    ..Default::default()
                },
                &pixels,
                1000,
            )
            .unwrap();

        assert!(ledger.is_pin_shm_alive(42));
        assert!(ledger.should_fast_relaunch_overlay());

        // 模拟 P3 重启后以只读 FILE_MAP_READ 直接零磁盘解码映射 P1 持有的原始 BGRA SHM
        let ro_bytes = size_of::<FrameShmHeader>() + 32;
        let ro = SharedMemoryMapping::open_named(&shm_name, ro_bytes, false).unwrap();
        unsafe {
            let hdr = &*(ro.as_ptr() as *const FrameShmHeader);
            assert!(hdr.is_valid());
            assert_eq!(hdr.width, 4);
            assert_eq!(hdr.height, 2);
            assert_eq!(hdr.dpi_x, 144);
            assert_eq!(hdr.color_profile_crc, 0xDEAD_BEEF);
        }

        // 验证 restoreLedger 载荷、信封路由与磁盘 JSON 镜像
        let payload = ledger.build_restore_ledger_payload();
        assert_eq!(payload["zeroDiskDecode"], json!(true));
        assert_eq!(payload["pins"].as_array().unwrap().len(), 1);
        let env = ledger.build_restore_ledger_envelope();
        assert_eq!(env.target, "overlay");
        assert_eq!(env.method, RESTORE_LEDGER_METHOD);
        assert!(dir.join(SSOT_MIRROR_FILENAME).is_file());

        // 验证 tray_minimized_hwnds 单独恢复与 Drop 自动 SW_RESTORE 兜底
        ledger.register_tray_minimized_hwnd(
            TrayMinimizedRecord {
                hwnd: 0x1001,
                title: "Notepad".to_string(),
                exe_name: "notepad.exe".to_string(),
                minimized_at_ms: 1100,
            },
            1100,
        );
        ledger.register_tray_minimized_hwnd(
            TrayMinimizedRecord {
                hwnd: 0x2002,
                title: "Terminal".to_string(),
                exe_name: "wt.exe".to_string(),
                minimized_at_ms: 1150,
            },
            1150,
        );
        assert!(ledger.restore_tray_minimized_hwnd(0x1001, 1200));
        drop(ledger);
        assert_eq!(*restorer.restored.lock().unwrap(), vec![0x1001, 0x2002]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
