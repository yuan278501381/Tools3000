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

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_capture_pin::{
    PinRectI, PinSessionRawEntry, PinSessionRecord as DiskPinSessionRecord, PinSessionStore,
};
use t3k_ipc::{FrameShmHeader, HostEnvelope, SharedMemoryMapping, pin_shm_name};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::fs_atomic::atomic_write_str;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{IsWindow, SW_RESTORE, ShowWindow};

const SSOT_MIRROR_FILENAME: &str = "overlay_session_ssot.json";
const PIN_SESSION_SUBDIR_NAME: &str = "pin_session";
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

const fn default_active_pin_filter() -> i32 {
    -1
}

/// 可序列化磁盘镜像快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayLedgerSnapshot {
    pub pins: Vec<PinSessionRecord>,
    pub always_on_top_hwnds: Vec<AlwaysOnTopRecord>,
    pub tray_minimized_hwnds: Vec<TrayMinimizedRecord>,
    pub auxiliary_overlays: AuxiliaryOverlayState,
    #[serde(default = "default_active_pin_filter")]
    pub active_pin_filter: i32,
    #[serde(default)]
    pub all_pins_hidden: bool,
}

impl Default for OverlayLedgerSnapshot {
    fn default() -> Self {
        Self {
            pins: Vec::new(),
            always_on_top_hwnds: Vec::new(),
            tray_minimized_hwnds: Vec::new(),
            auxiliary_overlays: AuxiliaryOverlayState::default(),
            active_pin_filter: -1,
            all_pins_hidden: false,
        }
    }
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
    pin_session_dirty: bool,
    startup_restore_aborted: bool,
    pins: BTreeMap<u64, PinSessionRecord>,
    pin_shm_handles: HashMap<u64, SharedMemoryMapping>,
    always_on_top: BTreeMap<usize, AlwaysOnTopRecord>,
    tray_minimized: BTreeMap<usize, TrayMinimizedRecord>,
    auxiliary: AuxiliaryOverlayState,
    active_pin_filter: i32,
    all_pins_hidden: bool,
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
                pin_session_dirty: false,
                startup_restore_aborted: false,
                pins: BTreeMap::new(),
                pin_shm_handles: HashMap::new(),
                always_on_top: BTreeMap::new(),
                tray_minimized: BTreeMap::new(),
                auxiliary: AuxiliaryOverlayState::default(),
                active_pin_filter: -1,
                all_pins_hidden: false,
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
        g.pin_session_dirty = true;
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
        g.pin_session_dirty = true;
        Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        existed
    }

    /// 移除贴图并释放 P1 持有的对应 BGRA 共享内存句柄（绝不覆盖 `active_pin_filter`）。
    pub fn remove_pin(&self, pin_id: u64, now_ms: u64) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let removed = g.pins.remove(&pin_id).is_some();
        g.pin_shm_handles.remove(&pin_id);
        if removed {
            g.dirty = true;
            g.pin_session_dirty = true;
            Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        }
        removed
    }

    /// 返回当前贴图分组过滤器的权威值（`-1` = 全部，`0` = 未分组，`1..=32` = 指定组）。
    pub fn active_pin_filter(&self) -> i32 {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .active_pin_filter
    }

    /// 返回当前全部贴图是否处于全局隐藏状态。
    pub fn all_pins_hidden(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .all_pins_hidden
    }

    /// 设置贴图分组过滤器（合法值 `-1` / `0` / `1..=32`，越界回落 `-1`）。
    pub fn set_filter(&self, group_id: i32, now_ms: u64) -> i32 {
        let norm = if group_id == -1 || group_id == 0 || (1..=32).contains(&group_id) {
            group_id
        } else {
            -1
        };
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.active_pin_filter = norm;
        g.dirty = true;
        g.pin_session_dirty = true;
        Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        norm
    }

    /// 显式设置全部贴图隐藏状态。
    pub fn set_all_hidden(&self, hidden: bool, now_ms: u64) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.all_pins_hidden = hidden;
        g.dirty = true;
        g.pin_session_dirty = true;
        Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        hidden
    }

    /// 切换全部贴图显隐并返回切换后的 `all_pins_hidden`。
    pub fn toggle_all_hidden(&self, now_ms: u64) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.all_pins_hidden = !g.all_pins_hidden;
        let next = g.all_pins_hidden;
        g.dirty = true;
        g.pin_session_dirty = true;
        Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        next
    }

    fn next_available_group_id_locked(
        g: &LedgerInner,
        custom_group_ids: &BTreeSet<i32>,
    ) -> i32 {
        let mut used = custom_group_ids.clone();
        for p in g.pins.values() {
            if let Ok(gid) = p.group_id.trim().parse::<i32>()
                && (1..=32).contains(&gid)
            {
                used.insert(gid);
            }
        }
        (1..=32).find(|gid| !used.contains(gid)).unwrap_or(32)
    }

    /// 查询下一个可用分组 ID（`1..=32` 首个未被活跃贴图或自定义组占用的最小 ID，全满时回落 `32`）。
    pub fn next_available_group_id(&self, custom_group_ids: &BTreeSet<i32>) -> i32 {
        let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        Self::next_available_group_id_locked(&g, custom_group_ids)
    }

    /// 将所有未分组贴图（`group_id` 为空或 `"0"`）归入下一个空闲组（上限 `32`），返回 `(group_id, moved_count)`。
    pub fn auto_group_ungrouped(
        &self,
        custom_group_ids: &BTreeSet<i32>,
        now_ms: u64,
    ) -> (i32, usize) {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let has_ungrouped = g
            .pins
            .values()
            .any(|p| p.group_id.trim().is_empty() || p.group_id.trim() == "0");
        if !has_ungrouped {
            return (0, 0);
        }
        let target_gid = Self::next_available_group_id_locked(&g, custom_group_ids);
        let gid_str = target_gid.to_string();
        let mut moved = 0usize;
        for p in g.pins.values_mut() {
            if p.group_id.trim().is_empty() || p.group_id.trim() == "0" {
                p.group_id = gid_str.clone();
                moved += 1;
            }
        }
        if moved > 0 {
            g.dirty = true;
            g.pin_session_dirty = true;
            Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        }
        (target_gid, moved)
    }

    /// 解散指定分组：组内贴图 `group_id` 归 `"0"`，若当前激活过滤器命中该组则复位 `-1`，返回受影响张数。
    pub fn dissolve_group(&self, group_id: i32, now_ms: u64) -> usize {
        if !(1..=32).contains(&group_id) {
            return 0;
        }
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let mut affected = 0usize;
        for p in g.pins.values_mut() {
            if p.group_id.trim().parse::<i32>().ok() == Some(group_id) {
                p.group_id = "0".to_string();
                affected += 1;
            }
        }
        let mut state_changed = affected > 0;
        if g.active_pin_filter == group_id {
            g.active_pin_filter = -1;
            state_changed = true;
        }
        if state_changed {
            g.dirty = true;
            g.pin_session_dirty = true;
            Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        }
        affected
    }

    /// 关闭指定分组内的全部贴图并释放其 BGRA SHM 句柄，返回关闭张数。
    pub fn close_group(&self, group_id: i32, now_ms: u64) -> usize {
        if !(1..=32).contains(&group_id) {
            return 0;
        }
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let target_ids: Vec<u64> = g
            .pins
            .iter()
            .filter(|(_, p)| p.group_id.trim().parse::<i32>().ok() == Some(group_id))
            .map(|(&id, _)| id)
            .collect();
        let mut closed = 0usize;
        for id in target_ids {
            if g.pins.remove(&id).is_some() {
                g.pin_shm_handles.remove(&id);
                closed += 1;
            }
        }
        if closed > 0 {
            g.dirty = true;
            g.pin_session_dirty = true;
            Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        }
        closed
    }

    /// 清空全部活跃贴图并复位分组过滤与隐藏状态，返回关闭张数。
    pub fn close_all_pins(&self, now_ms: u64) -> usize {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let closed = g.pins.len();
        g.pins.clear();
        g.pin_shm_handles.clear();
        g.active_pin_filter = -1;
        g.all_pins_hidden = false;
        g.dirty = true;
        g.pin_session_dirty = true;
        Self::maybe_flush_mirror_locked(&mut g, now_ms, false);
        closed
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

    /// 清空全部置顶窗口登记（用于一键取消全部置顶、关闭置顶开关或 P3 优雅退场）。
    pub fn clear_all_always_on_top(&self, now_ms: u64) -> usize {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let count = g.always_on_top.len();
        if count > 0 {
            g.always_on_top.clear();
            g.dirty = true;
            Self::maybe_flush_mirror_locked(&mut g, now_ms, true);
        }
        count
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
            active_pin_filter: g.active_pin_filter,
            all_pins_hidden: g.all_pins_hidden,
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
            "activePinFilter": snap.active_pin_filter,
            "allPinsHidden": snap.all_pins_hidden,
        })
    }

    /// 构造可直接通过 P1<->P3 双工管道下发的 `overlay.restoreLedger` 控制信封。
    pub fn build_restore_ledger_envelope(&self) -> HostEnvelope {
        HostEnvelope::cmd("overlay", RESTORE_LEDGER_METHOD, self.build_restore_ledger_payload())
    }

    /// 强制刷盘 `data_dir/overlay_session_ssot.json` 并按需原子持久化 `PinSessionStore`。
    pub fn force_flush_mirror(&self, now_ms: u64) {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        Self::maybe_flush_mirror_locked(&mut g, now_ms, true);
        if g.pin_session_dirty
            && let Err(err) = Self::persist_pin_session_store_locked(&mut g)
        {
            t3k_warn!("持久化 PinSessionStore 失败: {err}");
        }
    }

    /// 返回当前非探针模式下 `PinSessionStore` 持久化目录 (`<data_dir>/pin_session`)。
    pub fn pin_session_dir(&self) -> Option<PathBuf> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .mirror_path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|d| d.join(PIN_SESSION_SUBDIR_NAME))
    }

    /// 返回本轮会话期间贴图账本是否发生过新增/更新/删除变更。
    pub fn has_pin_session_dirty(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pin_session_dirty
    }

    /// 标记启动恢复是否因停机信号提前中止（中止时即便外层标志置位也不得用空账本覆盖磁盘会话）。
    pub fn mark_pin_startup_restore_aborted(&self, aborted: bool) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .startup_restore_aborted = aborted;
    }

    /// 查询启动恢复是否曾因停机信号提前中止。
    pub fn is_pin_startup_restore_aborted(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .startup_restore_aborted
    }

    /// 显式将当前账本内所有活跃贴图及其未压缩 BGRA SHM 帧原子持久化到 `PinSessionStore`。
    /// 若尚未完成启动恢复（或恢复被停机中止）且本轮未产生贴图变更 (`!pin_session_dirty`)，严禁以空账本覆写清空磁盘会话。
    pub fn persist_pin_session_to_disk(&self, startup_restore_done: bool) -> Result<usize, String> {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if (!startup_restore_done || g.startup_restore_aborted) && !g.pin_session_dirty {
            return Ok(0);
        }
        Self::persist_pin_session_store_locked(&mut g)
    }

    /// 清空磁盘持久化的 `PinSessionStore`（用于关闭 `restorePinsOnStartup` 时防陈旧贴图残留）。
    pub fn clear_persisted_pin_session(&self) -> Result<(), String> {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.pin_session_dirty = false;
        let Some(dir) = g
            .mirror_path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|d| d.join(PIN_SESSION_SUBDIR_NAME))
        else {
            return Ok(());
        };
        if dir.join("session.json").is_file() {
            PinSessionStore::new(dir).clear_session()?;
        }
        Ok(())
    }

    /// 从磁盘 `PinSessionStore` 加载会话并执行多屏安全钳位后写入 P1 `OverlaySessionLedger`（分配 BGRA SHM）。
    pub fn restore_pin_session_from_disk(
        &self,
        monitor_work_areas: &[(i32, i32, i32, i32)],
        primary_work_area: (i32, i32, i32, i32),
        now_ms: u64,
    ) -> Result<usize, String> {
        let Some(session_dir) = self.pin_session_dir() else {
            return Ok(0);
        };
        let store = PinSessionStore::new(session_dir);
        if !store.has_persisted_session() {
            return Ok(0);
        }
        let monitors: Vec<PinRectI> = monitor_work_areas
            .iter()
            .map(|&(l, t, r, b)| PinRectI::new(l, t, r, b))
            .collect();
        let primary = PinRectI::new(
            primary_work_area.0,
            primary_work_area.1,
            primary_work_area.2,
            primary_work_area.3,
        );
        let Some((doc, raw_items)) = store.load_raw_bgra_session(&monitors, primary)? else {
            return Ok(0);
        };
        if raw_items.is_empty() {
            return Ok(0);
        }

        let mut next_fallback_id = 100u64;
        let mut restored = 0usize;
        for entry in raw_items {
            let parsed_id = entry
                .record
                .id
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|&v| v != 0)
                .unwrap_or_else(|| {
                    let id = next_fallback_id;
                    next_fallback_id = next_fallback_id.saturating_add(1);
                    id
                });
            next_fallback_id = next_fallback_id.max(parsed_id.saturating_add(1));

            let group_id = if entry.record.group_id > 0 {
                entry.record.group_id.to_string()
            } else {
                String::new()
            };
            let rec = PinSessionRecord {
                pin_id: parsed_id,
                rect: LedgerRect {
                    x: entry.record.rect.left,
                    y: entry.record.rect.top,
                    width: entry.record.rect.width().max(1),
                    height: entry.record.rect.height().max(1),
                },
                dpi: entry.record.dpi.max(96),
                opacity: entry.record.opacity.clamp(0.1, 1.0),
                zoom_scale: entry.record.scale.clamp(0.05, 16.0),
                collapsed: entry.record.collapsed,
                locked: entry.record.locked,
                click_through: entry.record.click_through,
                group_id,
                note_text: entry.record.note,
                shm_mapping_name: String::new(),
                sidecar_key: entry.record.sidecar_key,
                width: entry.width,
                height: entry.height,
                stride: entry.stride,
                color_profile_crc: 0,
                rotation_deg: entry.record.rotation_deg,
                flip_h: entry.record.flip_h,
                flip_v: entry.record.flip_v,
                grayscale: entry.record.grayscale,
                inverted: entry.record.inverted,
                translate_mode: entry.record.translate_mode,
                translate_target_lang: entry.record.translate_target_lang,
                clipboard_item_id: entry.record.clipboard_item_id,
                content_hash: entry.record.content_hash,
            };
            if self
                .upsert_pin_with_bgra(rec, &entry.bgra_pixels, now_ms)
                .is_ok()
            {
                restored += 1;
            }
        }
        if let Ok(mut g) = self.inner.lock() {
            g.active_pin_filter = if doc.active_group_filter == -1
                || doc.active_group_filter == 0
                || (1..=32).contains(&doc.active_group_filter)
            {
                doc.active_group_filter
            } else {
                -1
            };
            g.all_pins_hidden = doc.all_hidden;
            g.pin_session_dirty = false;
            g.startup_restore_aborted = false;
        }
        Ok(restored)
    }

    fn persist_pin_session_store_locked(g: &mut LedgerInner) -> Result<usize, String> {
        let Some(session_dir) = g
            .mirror_path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|d| d.join(PIN_SESSION_SUBDIR_NAME))
        else {
            g.pin_session_dirty = false;
            return Ok(0);
        };

        let mut entries = Vec::with_capacity(g.pins.len());
        for (&pin_id, rec) in &g.pins {
            let Some(mapping) = g.pin_shm_handles.get(&pin_id) else {
                continue;
            };
            let min_stride = rec.width.saturating_mul(4);
            let stride = rec.stride.max(min_stride);
            let expected = (stride as usize).saturating_mul(rec.height as usize);
            let total = size_of::<FrameShmHeader>().saturating_add(expected);
            if rec.width == 0 || rec.height == 0 || mapping.len() < total {
                continue;
            }
            let bgra_pixels = unsafe {
                let ptr = mapping.as_ptr().add(size_of::<FrameShmHeader>());
                std::slice::from_raw_parts(ptr, expected).to_vec()
            };
            let disk_rec = DiskPinSessionRecord {
                id: pin_id.to_string(),
                media_file: String::new(),
                rect: PinRectI::from_xywh(
                    rec.rect.x,
                    rec.rect.y,
                    rec.rect.width.max(1),
                    rec.rect.height.max(1),
                ),
                orig_width: rec.width,
                orig_height: rec.height,
                scale: rec.zoom_scale,
                opacity: rec.opacity,
                group_id: rec.group_id.trim().parse::<i32>().unwrap_or(0),
                collapsed: rec.collapsed,
                always_on_top: true,
                click_through: rec.click_through,
                show_shadow: true,
                show_border: true,
                inverted: rec.inverted,
                grayscale: rec.grayscale,
                note: rec.note_text.clone(),
                source_text: String::new(),
                dpi: rec.dpi.max(96),
                locked: rec.locked,
                sidecar_key: rec.sidecar_key.clone(),
                clipboard_item_id: rec.clipboard_item_id,
                content_hash: rec.content_hash.clone(),
                rotation_deg: rec.rotation_deg,
                flip_h: rec.flip_h,
                flip_v: rec.flip_v,
                translate_mode: rec.translate_mode.clone(),
                translate_target_lang: rec.translate_target_lang.clone(),
            };
            entries.push(PinSessionRawEntry {
                record: disk_rec,
                width: rec.width,
                height: rec.height,
                stride,
                bgra_pixels,
            });
        }

        let count = PinSessionStore::new(session_dir).save_raw_bgra_entries(
            &entries,
            g.active_pin_filter,
            g.all_pins_hidden,
        )?;
        g.pin_session_dirty = false;
        Ok(count)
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
            active_pin_filter: g.active_pin_filter,
            all_pins_hidden: g.all_pins_hidden,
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

        // 模拟程序重启：从磁盘 PinSessionStore 恢复贴图至新账本并分配全新 BGRA SHM
        let ledger2 = OverlaySessionLedger::with_restorer(
            &ns,
            std::process::id(),
            Some(&dir),
            false,
            Arc::new(MockRestorer::new()),
        );
        let restored_cnt = ledger2
            .restore_pin_session_from_disk(&[(0, 0, 1920, 1040)], (0, 0, 1920, 1040), 2000)
            .unwrap();
        assert_eq!(restored_cnt, 1);
        let snap2 = ledger2.snapshot();
        assert_eq!(snap2.pins.len(), 1);
        assert_eq!(snap2.pins[0].pin_id, 42);
        assert_eq!(snap2.pins[0].note_text, "hello");
        assert_eq!(snap2.pins[0].sidecar_key, "sc_42");
        assert!(ledger2.is_pin_shm_alive(42));
        drop(ledger2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn group_filter_hidden_auto_group_dissolve_and_close_never_clobbered_by_metadata_updates() {
        let ledger = OverlaySessionLedger::new(
            format!("T3kPinGroupOps_{}", std::process::id()),
            std::process::id(),
            None,
            true,
        );
        let px = vec![0xFFu8; 2 * 2 * 4];
        for id in [1u64, 2u64, 3u64] {
            ledger
                .upsert_pin_with_bgra(
                    PinSessionRecord {
                        pin_id: id,
                        rect: LedgerRect {
                            x: 10,
                            y: 20,
                            width: 2,
                            height: 2,
                        },
                        width: 2,
                        height: 2,
                        stride: 8,
                        group_id: if id == 3 { "1".to_string() } else { "0".to_string() },
                        ..Default::default()
                    },
                    &px,
                    100,
                )
                .unwrap();
        }
        assert_eq!(ledger.active_pin_filter(), -1);
        assert!(!ledger.all_pins_hidden());

        let mut custom = BTreeSet::new();
        custom.insert(2);
        assert_eq!(ledger.next_available_group_id(&custom), 3);

        let (assigned_gid, moved) = ledger.auto_group_ungrouped(&custom, 200);
        assert_eq!(assigned_gid, 3);
        assert_eq!(moved, 2);

        assert_eq!(ledger.set_filter(3, 210), 3);
        assert!(ledger.set_all_hidden(true, 220));

        // 模拟 OverlayHost 回传 remove_pin / update_pin_metadata：不得覆盖 active_pin_filter 与 all_pins_hidden
        assert!(ledger.remove_pin(3, 230));
        assert_eq!(ledger.active_pin_filter(), 3);
        assert!(ledger.all_pins_hidden());

        assert_eq!(ledger.dissolve_group(3, 240), 2);
        assert_eq!(ledger.active_pin_filter(), -1);

        ledger
            .upsert_pin_with_bgra(
                PinSessionRecord {
                    pin_id: 9,
                    rect: LedgerRect {
                        x: 0,
                        y: 0,
                        width: 2,
                        height: 2,
                    },
                    width: 2,
                    height: 2,
                    stride: 8,
                    group_id: "5".to_string(),
                    ..Default::default()
                },
                &px,
                250,
            )
            .unwrap();
        assert_eq!(ledger.close_group(5, 260), 1);
        assert!(!ledger.is_pin_shm_alive(9));
    }
}
