// ─────────────────────────────────────────────────────────────────────────────
// features/quick_switch/mod.rs — Quick Switch v2 纯算法核心（MRU 排序/JIS 防护/防抖/预览归一化）
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(feature = "windows-pal")]
mod win_host;
#[cfg(feature = "windows-pal")]
pub use win_host::*;

#[cfg(test)]
mod tests;

use crate::core::geometry::{compute_normalized_window_rect, RectI};
use crate::core::topology::monitor_for_rect;
use crate::core::win_utils::{is_windows_native_task_switcher_window, MonitorInfo};
use std::sync::atomic::AtomicBool;
use std::time::Instant;
#[cfg(feature = "windows-pal")]
use std::sync::atomic::{AtomicU32, Ordering};
#[cfg(feature = "windows-pal")]
use crate::core::constants::HOST_QUICKSWITCH_BOUNDS_MSG_NAME;
#[cfg(feature = "windows-pal")]
use crate::core::win_utils::{query_process_creation_time, to_wide};
#[cfg(feature = "windows-pal")]
use windows::core::PCWSTR;
#[cfg(feature = "windows-pal")]
use windows::Win32::Foundation::HWND;
#[cfg(feature = "windows-pal")]
use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, RegisterWindowMessageW};

const QS_ALT_UP_WATCHDOG_MIN_ELAPSED_MS: u128 = crate::core::constants::QS_ALT_UP_WATCHDOG_MIN_ELAPSED_MS;
const QS_ALT_UP_WATCHDOG_TICKS: u8 = crate::core::constants::QS_ALT_UP_WATCHDOG_TICKS;

/// 供独立低级键盘钩子线程无锁读取的 QuickSwitch 打开状态与搜索锁定状态
pub static QUICK_SWITCH_IS_OPEN: AtomicBool = AtomicBool::new(false);
pub static QUICK_SWITCH_SEARCH_LOCKED: AtomicBool = AtomicBool::new(false);
pub static QUICK_SWITCH_HAS_QUERY: AtomicBool = AtomicBool::new(false);
#[cfg(feature = "windows-pal")]
static QS_HOST_BOUNDS_MSG: AtomicU32 = AtomicU32::new(0);

pub(super) const MIN_WIN_W_DIP: f32 = 580.0;
pub(super) const MIN_WIN_H_DIP: f32 = 340.0;
/// 键盘导航/开窗后阻断静默鼠标悬停抢选的防抖时间窗（毫秒）
const QS_HOVER_GUARD_MS: u128 = 250;
/// 触发鼠标悬停接管选中项所需的最小物理光标位移（像素）
const QS_HOVER_MIN_MOVE_PX: i32 = 4;
/// 事件驱动真 MRU 前景栈最大容量（免疫 WS_EX_TOPMOST 置顶窗打乱 Z-Order）
pub(super) const MAX_MRU_HISTORY: usize = 64;
/// 极速乒乓切窗 (A <-> B) 提交后的前景态宽限窗（毫秒）：
/// 防止 UWP / 跨进程异步切前台尚未落稳前用户再次轻点 Alt+Tab 时读到旧前景导致原地踏步。
pub(super) const COMMIT_FG_GRACE_MS: u128 = 120;

/// Win32 主语言常量：`LANG_JAPANESE (0x11)`，用于识别日本语 IME / JIS 键盘布局。
const WIN32_PRIMARY_LANG_JAPANESE: u16 = 0x11;
/// 物理键盘左上角（Esc 下方）硬件扫描码：US ANSI 为 `` ` `` / `~`，JIS 106/109 为「半角/全角 | 漢字」。
const SCAN_CODE_OEM3_GRAVE_OR_HANKAKU: u32 = 0x29;
/// 日语 JIS「半角/全角」及 IME 开关相关虚拟键码（`VK_OEM_3`, `VK_KANJI`, `VK_OEM_AUTO`, `VK_OEM_ENLW`）。
const VK_OEM_3_CODE: u16 = 0xC0;
const VK_KANJI_CODE: u16 = 0x19;
const VK_OEM_AUTO_CODE: u16 = 0xF3;
const VK_OEM_ENLW_CODE: u16 = 0xF4;

/// 纯函数：检测当前按键与前景键盘布局是否属于日语键盘 / Japanese IME 的 `Alt+半角/全角` 冲突键。
///
/// 防护机理：
/// 1. 在 Windows 上使用日本语 IME（无论是 JIS 106/109 键盘，还是 101/102 US 键盘搭配 Microsoft Japanese IME），
///    按下 `Alt + 半角/全角`（左上角扫描码 `0x29`）是系统级日文假名/英数 IME 开关热键；
/// 2. 在 101 键盘 + 日语 IME 及部分 RDP / 虚拟键盘驱动下，该键上报的虚拟键码正是 `VK_OEM_3 (0xC0)`；
/// 3. 当检测到前景线程键盘布局 (`HKL`) 的输入语言（低 16 位）或标准键盘布局（高 16 位）主语言为 `LANG_JAPANESE (0x11)`，
///    且触发 `VK_OEM_3` 于扫描码 `0x29`（或无扫描码 `0`）时，或者收到 `VK_KANJI / VK_OEM_AUTO / VK_OEM_ENLW` 时，
///    安全避让并放行给系统 IME，绝不误触发同应用切窗 (`Alt+\``)；
/// 4. 非日语键盘布局（`en-US` / `zh-CN` / `de-DE` 等）及 JIS 键盘 `P` 右侧的 `@ / \``（扫描码 `0x1A`）不受影响。
/// 纯函数：解析 QuickSwitch 桌面原位缩略图预览的归一化矩形 `(nx, ny, nw, nh)`。
///
/// 防护机理（根治 `#430` 双屏最小化窗切窗崩溃）：
/// 1. 必须**先**解析窗口有效矩形 `wr`（最小化窗优先使用 `GetWindowPlacement` 还原矩形，
///    规避最小化图标哨兵坐标 `(-32000, -32000)`）；
/// 2. 再用真实矩形 `wr` 通过 `monitor_for_rect` 定位归属显示器（确保副屏最小化窗匹配到副屏而非主屏）；
/// 3. 最后统一经由零 panic 的 `compute_normalized_window_rect` 计算归一化矩形，恒满足 `nx + nw <= 1.0`。
pub(super) fn resolve_quick_switch_preview_norm_rect(
    win_rect: RectI,
    normal_placement_rect: Option<RectI>,
    is_minimized: bool,
    monitors: &[MonitorInfo],
    fallback_monitor: Option<&MonitorInfo>,
) -> Option<(f32, f32, f32, f32)> {
    const MIN_PREVIEW_NORM_SIZE: f32 = 0.10;
    let effective_rect = if is_minimized {
        normal_placement_rect
            .filter(|r| r.is_valid())
            .unwrap_or(win_rect)
    } else {
        win_rect
    };

    let has_overlap_with_any = effective_rect.is_valid()
        && monitors
            .iter()
            .any(|m| effective_rect.intersect(&m.physical_rect).is_some() || effective_rect.intersect(&m.work_rect).is_some());

    let mon = if has_overlap_with_any {
        monitor_for_rect(effective_rect, monitors)
    } else if is_minimized && normal_placement_rect.filter(|r| r.is_valid()).is_none() {
        // 最小化窗且 GetWindowPlacement 失败时，effective_rect 可能是 (-32000, -32000)，优先采用调用方回退屏
        fallback_monitor
            .cloned()
            .or_else(|| monitor_for_rect(effective_rect, monitors))
    } else {
        monitor_for_rect(effective_rect, monitors).or_else(|| fallback_monitor.cloned())
    }
    .or_else(|| monitors.first().cloned())?;

    Some(compute_normalized_window_rect(
        effective_rect,
        mon.work_rect,
        MIN_PREVIEW_NORM_SIZE,
    ))
}

#[inline]
pub const fn is_jis_hankaku_zenkaku_conflict(
    vk: u16,
    scan_code: u32,
    hkl_raw: isize,
) -> bool {
    if vk == VK_KANJI_CODE || vk == VK_OEM_AUTO_CODE || vk == VK_OEM_ENLW_CODE {
        return true;
    }
    if vk != VK_OEM_3_CODE {
        return false;
    }
    let hkl_u32 = (hkl_raw as usize) as u32;
    let low_primary = (hkl_u32 & 0x03FF) as u16;
    let high_word = ((hkl_u32 >> 16) & 0xFFFF) as u16;
    let high_is_japanese = (high_word & 0xF000) == 0
        && (high_word & 0x03FF) == WIN32_PRIMARY_LANG_JAPANESE;
    let is_japanese_layout = low_primary == WIN32_PRIMARY_LANG_JAPANESE || high_is_japanese;
    let is_top_left_key_or_unknown_scan =
        scan_code == SCAN_CODE_OEM3_GRAVE_OR_HANKAKU || scan_code == 0;
    is_japanese_layout && is_top_left_key_or_unknown_scan
}

/// 纯函数：维护最近使用窗口 MRU 栈（将最新前景窗口移至首位，去重并裁剪容量）
pub(super) fn update_mru_stack(mru: &mut Vec<isize>, hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    if let Some(pos) = mru.iter().position(|&h| h == hwnd_raw) {
        if pos == 0 {
            return;
        }
        mru.remove(pos);
    }
    mru.insert(0, hwnd_raw);
    if mru.len() > MAX_MRU_HISTORY {
        mru.truncate(MAX_MRU_HISTORY);
    }
}

/// 纯函数：按真 MRU 历史重排候选窗口列表（当前前景恒居 0 位，其余按最近使用先后排列，未入栈窗保留原 Z-Order）
/// 彻底解决 EnumWindows 将所有 WS_EX_TOPMOST 置顶窗口排在当前活动窗之前导致的 Alt+Tab 错切问题。
pub(super) fn sort_entries_by_mru<T>(
    items: &mut [T],
    mru: &[isize],
    current_fg_raw: isize,
    get_hwnd: impl Fn(&T) -> isize,
) {
    items.sort_by_key(|item| {
        let raw = get_hwnd(item);
        if current_fg_raw != 0 && raw == current_fg_raw {
            (0u8, 0usize)
        } else if let Some(pos) = mru.iter().position(|&h| h == raw) {
            (1u8, pos)
        } else {
            (2u8, usize::MAX)
        }
    });
}

/// 纯函数：求解 Alt+Tab 首次触发时的默认高亮索引
/// - 正向且 0 号位为当前活动窗 -> 选 1 号位（上一活动窗 B，实现精准 A <-> B 乒乓）；
/// - 正向且 0 号位不是当前活动窗（例如焦点在桌面/任务栏） -> 选 0 号位（直接回到最近工作窗）；
/// - 反向 (Alt+Shift+Tab) -> 选末位。
pub(super) fn resolve_initial_alt_tab_index(
    entry_hwnds: &[isize],
    current_fg_raw: isize,
    reverse: bool,
) -> usize {
    if entry_hwnds.len() <= 1 {
        return 0;
    }
    if reverse {
        return entry_hwnds.len() - 1;
    }
    if current_fg_raw != 0 && entry_hwnds[0] == current_fg_raw {
        1
    } else {
        0
    }
}

/// 鼠标防偷选守卫：检查距离上次键盘导航是否超过防抖窗口且光标发生真实物理位移 (>= 4px)
pub(super) fn should_accept_mouse_hover_select(
    last_keyboard_nav_at: Option<Instant>,
    last_cursor: Option<(i32, i32)>,
    current_cursor: (i32, i32),
    now: Instant,
) -> bool {
    if let Some(nav_at) = last_keyboard_nav_at
        && now.saturating_duration_since(nav_at).as_millis() < QS_HOVER_GUARD_MS {
            return false;
        }
    if let Some((lx, ly)) = last_cursor {
        let dx = (current_cursor.0 - lx).abs();
        let dy = (current_cursor.1 - ly).abs();
        if dx.max(dy) < QS_HOVER_MIN_MOVE_PX {
            return false;
        }
    }
    true
}

/// 失焦自动关闭守卫：
/// 1. 开窗后 280ms 保护期内忽略瞬态焦点抖动；
/// 2. 当通过 Alt+Tab 打开、尚未进入搜索锁定态、且物理 Alt 仍处于按住状态且未点击外部窗口（鼠标未按下）时，
///    严禁因壳层焦点微抖动误关闭面板（否则用户紧接按下的下一记 Tab 会漏给 Windows 原生切屏！）。
pub(super) fn should_dismiss_on_focus_loss(
    elapsed_since_open_ms: u128,
    opened_via_alt_tab: bool,
    search_mode: bool,
    alt_physically_held: bool,
    mouse_button_down: bool,
) -> bool {
    if elapsed_since_open_ms < 280 {
        return false;
    }
    if opened_via_alt_tab && !search_mode && alt_physically_held && !mouse_button_down {
        return false;
    }
    true
}

/// 瞬态失焦恢复聚焦策略：
/// - 仅在已进入搜索锁定态 (`search_mode == true`) 时，才允许在按住 Alt 且未点外部窗口的瞬态抖动中拉回搜索框焦点；
/// - 在纯 Alt+Tab 零抢焦导航态 (`search_mode == false`) 下，严禁反手调用 `focus_quick_switch_search()`
///   摘除 `WS_EX_NOACTIVATE` 并抢夺前台焦点，彻底杜绝与 Windows 11 `ForegroundStaging` 陷入 300-500ms 焦点的拉锯死循环！
#[inline]
pub(super) fn should_refocus_quick_switch_on_transient_focus_loss(
    search_mode: bool,
    alt_physically_held: bool,
    mouse_button_down: bool,
) -> bool {
    search_mode && alt_physically_held && !mouse_button_down
}

#[cfg(feature = "windows-pal")]
pub(super) fn host_bounds_msg_id() -> u32 {
    let cached = QS_HOST_BOUNDS_MSG.load(Ordering::Acquire);
    if cached != 0 {
        return cached;
    }
    let wide = to_wide(HOST_QUICKSWITCH_BOUNDS_MSG_NAME);
    let msg = unsafe { RegisterWindowMessageW(PCWSTR(wide.as_ptr())) };
    QS_HOST_BOUNDS_MSG.store(msg, Ordering::Release);
    msg
}

/// 需要委托主运行期其他模块执行的组合动作
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickSwitchDelegatedAction {
    None,
    Closed,
    TogglePinWindow(isize),
    MoveWindowToNextZone(isize),
    MinimizeWindowToTray(isize),
    RestoreTrayWindowAndClose(isize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SwitchScope {
    GlobalAll,
    SameApp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowActionKind {
    Minimize,
    Close,
    Kill,
}

/// 进程强身份标识（参考 AltTabio ProcessIdentity，防止 PID 复用误杀无辜进程）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ProcessIdentity {
    pub(super) pid: u32,
    pub(super) started_at: u64,
}

impl ProcessIdentity {
    #[cfg(feature = "windows-pal")]
    pub(super) fn capture(pid: u32) -> Self {
        Self {
            pid,
            started_at: query_process_creation_time(pid),
        }
    }

    #[cfg(feature = "windows-pal")]
    pub(super) fn verify_live(self, hwnd: HWND) -> bool {
        if self.pid <= 4 {
            return false;
        }
        let mut cur_pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut cur_pid));
        }
        if cur_pid != self.pid {
            return false;
        }
        if self.started_at == 0 {
            return true;
        }
        query_process_creation_time(self.pid) == self.started_at
    }
}

#[cfg(feature = "windows-pal")]
#[derive(Debug, Clone)]
pub(super) struct SwitchEntry {
    pub(super) info: crate::core::win_utils::WindowInfo,
    pub(super) identity: ProcessIdentity,
    pub(super) is_tray_hidden: bool,
    pub(super) score: i32,
}

/// 判断类名是否为 Windows 10/11 壳层过渡窗口或原生 Alt+Tab 切换器
///（ForegroundStaging / MultitaskingViewFrame / TaskSwitcherWnd / TaskSwitcherOverlayWnd / XamlExplorerHostIslandWindow），
/// 避免这些瞬态系统壳层句柄污染 MRU 历史栈、误触发外部点击关闭或误发 0xE8 菜单抑制掩码。
#[inline]
pub(crate) fn is_transient_shell_staging_class(class_name: &str) -> bool {
    is_windows_native_task_switcher_window(class_name, None)
}

/// 纯函数：Alt 释放防卡死看门狗状态转移（仅在 Alt+Tab 非搜索锁定态活跃期间以 12ms 节拍调用，关闭即停表 0% CPU）：
/// 若外部安全桌面 / UAC / 第三方软件意外吞掉了物理 Alt UP，连续确认 `QS_ALT_UP_WATCHDOG_TICKS` 帧（≈48ms）
/// 全部 Alt 键已物理抬起后自动自愈提交切窗，物理杜绝面板永久卡死。
#[inline]
pub(crate) fn should_auto_commit_stale_alt_release(
    opened_via_alt_tab: bool,
    search_mode: bool,
    elapsed_ms: u128,
    async_alt_down: bool,
    consecutive_up_ticks: u8,
) -> (bool, u8) {
    if !opened_via_alt_tab || search_mode || elapsed_ms < QS_ALT_UP_WATCHDOG_MIN_ELAPSED_MS || async_alt_down
    {
        return (false, 0);
    }
    let next = consecutive_up_ticks.saturating_add(1);
    (next >= QS_ALT_UP_WATCHDOG_TICKS, next)
}

/// 跨会话有界 LRU 图标缓存容量上限（单图标 48x48 RGBA8 约 9KB，128 项峰值仅 ~1.1MB）。
pub(crate) const PERSISTENT_ICON_CACHE_MAX_ENTRIES: usize = 128;

pub(crate) type CachedRgbaIcon = (u32, u32, Vec<u8>);

/// QuickSwitch 跨会话有界两级图标缓存（纯逻辑可单测）：
/// - 一级键 `(hwnd_raw, pid)`：精准保留多用户浏览器等单窗独立图标，防 HWND 句柄复用误串；
/// - 二级键 `shared_key`（小写 exe 路径或 `aumid:...`）：新开同应用窗首帧 0ms 瞬出共享高清图标；
/// - 当显示器 DPI (`icon_px`) 或深浅主题 (`dark_theme`) 变更时自动整库失效重建，绝不残留错色图标。
#[derive(Debug, Default)]
pub(crate) struct PersistentIconCache {
    icon_px: u32,
    dark_theme: bool,
    access_seq: u64,
    by_hwnd: std::collections::HashMap<(isize, u32), (u64, CachedRgbaIcon)>,
    by_shared: std::collections::HashMap<String, (u64, CachedRgbaIcon)>,
}

impl PersistentIconCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 校验当前分辨率与深浅主题；任一变更即清空重来。
    pub(crate) fn sync_context(&mut self, icon_px: u32, dark_theme: bool) {
        if self.icon_px != icon_px || self.dark_theme != dark_theme {
            self.by_hwnd.clear();
            self.by_shared.clear();
            self.access_seq = 0;
            self.icon_px = icon_px;
            self.dark_theme = dark_theme;
        }
    }

    fn next_seq(&mut self) -> u64 {
        self.access_seq = self.access_seq.wrapping_add(1).max(1);
        self.access_seq
    }

    /// 一级精准命中 `(hwnd_raw, pid)`。
    pub(crate) fn get_exact(&mut self, hwnd_raw: isize, pid: u32) -> Option<CachedRgbaIcon> {
        let seq = self.next_seq();
        if let Some((ts, icon)) = self.by_hwnd.get_mut(&(hwnd_raw, pid)) {
            *ts = seq;
            return Some(icon.clone());
        }
        None
    }

    /// 二级应用级共享命中（普通 Win32 exe 路径小写或 UWP `aumid:...`）。
    pub(crate) fn get_shared(&mut self, shared_key: &str) -> Option<CachedRgbaIcon> {
        if shared_key.is_empty() {
            return None;
        }
        let seq = self.next_seq();
        if let Some((ts, icon)) = self.by_shared.get_mut(shared_key) {
            *ts = seq;
            return Some(icon.clone());
        }
        None
    }

    pub(crate) fn put(
        &mut self,
        hwnd_raw: isize,
        pid: u32,
        shared_key: Option<&str>,
        icon: CachedRgbaIcon,
    ) {
        let seq = self.next_seq();
        if hwnd_raw != 0 && pid != 0 {
            self.by_hwnd.insert((hwnd_raw, pid), (seq, icon.clone()));
            if self.by_hwnd.len() > PERSISTENT_ICON_CACHE_MAX_ENTRIES
                && let Some((&oldest_k, _)) = self.by_hwnd.iter().min_by_key(|(_, (s, _))| *s)
            {
                self.by_hwnd.remove(&oldest_k);
            }
        }
        if let Some(sk) = shared_key
            && !sk.is_empty()
        {
            self.by_shared.insert(sk.to_string(), (seq, icon));
            if self.by_shared.len() > PERSISTENT_ICON_CACHE_MAX_ENTRIES
                && let Some((oldest_k, _)) = self
                    .by_shared
                    .iter()
                    .min_by_key(|(_, (s, _))| *s)
                    .map(|(k, v)| (k.clone(), v.0))
            {
                self.by_shared.remove(&oldest_k);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn exact_len(&self) -> usize {
        self.by_hwnd.len()
    }
}
