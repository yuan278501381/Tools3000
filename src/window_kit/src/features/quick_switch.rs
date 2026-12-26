// ─────────────────────────────────────────────────────────────────────────────
// features/quick_switch.rs — Quick Switch v2（Slint 1.19 极简美学 + 双轨道 + DWM 实时预览）
//
// 1:1 吸收 vibeslop/AltTabio 纯净比例美学并深度融合 Tools3000 生态:
//   1. 视觉对标 AltTabio：浅色柔和灰白 (#F3F3F3) / 深色曜石炭黑 (#111216) +
//      动态强调色柔和选中胶囊 + 1px 发丝可拖分割线 + 28px 真实应用彩色图标 +
//      默认隐形打字才浮现的中文拼音搜索胶囊 + 右栏 60FPS DwmRegisterThumbnail 零拷贝预览；
//   2. 双独立切窗轨道：全局增强 Alt+Tab（含托盘窗一键捞回） + 独立同应用 Alt+`；
//   3. 窗口操控中枢：F4(关闭)/F5(最小化)/F6(最大化)/F7(还原)/F8(防误杀强杀)/F9(降权新开) +
//      Ctrl+P(置顶)/Ctrl+Z(下一分区)/Ctrl+T(托盘收纳或捞回)/Ctrl+D(切换原位投影) + 悬停微晶条；
//   4. 跨多屏 8 向自由拖缩与分割线记忆持久化，拔屏自动回退存活屏幕。
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::app_icon::compute_icon_target_px_for_dpi;
use crate::core::config::WindowKitConfig;
use crate::core::constants::{
    FILE_QUICKSWITCH_BOUNDS_RESULT, HOST_MESSAGE_WINDOW_CLASS, HOST_QUICKSWITCH_BOUNDS_MSG_NAME,
    QS_ALT_UP_WATCHDOG_MIN_ELAPSED_MS, QS_ALT_UP_WATCHDOG_TICKS,
};
use crate::core::geometry::{
    clamp_finite_f32, clamp_i32_safe, compute_normalized_window_rect, RectI,
};
use crate::core::i18n::UiKey;
use crate::core::input_coherence;
use crate::core::json::JsonValue;
use crate::core::pinyin::score_window_match;
use crate::core::topology::{
    ensure_window_rect_on_live_monitors, NormalizedWorkRect, VirtualDesktopFilter,
};
use crate::core::win_utils::{
    activate_window_or_popup, close_window_async, enumerate_monitors, enumerate_user_windows,
    extract_window_icon_rgba8_themed, get_window_aumid, get_window_class_name,
    get_window_normal_placement_rect, get_window_process_info, is_uwp_frame_class,
    kill_window_process_safe, minimize_window_async, monitor_for_hwnd, monitor_for_point,
    monitor_for_rect, query_process_creation_time, spawn_process_with_elevation_policy, to_wide,
    write_text_file_atomic, MonitorInfo, WindowInfo,
};
use crate::render::d2d::SharedGraphics;
use crate::ui_slint::{
    begin_quick_switch_session, focus_quick_switch_search, hide_quick_switch,
    hide_quick_switch_and_activate, invalidate_quick_switch_session, show_or_update_quick_switch,
    QuickSwitchRowData, QuickSwitchViewState, SlintThemeSpec, SlintUiEvent,
};
use crate::{wk_debug, wk_info};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LBUTTON, VK_LMENU, VK_MENU, VK_RBUTTON, VK_RMENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetAncestor, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, IsWindow, PostMessageW, RegisterWindowMessageW, ShowWindowAsync,
    GA_ROOT, GWL_EXSTYLE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, WS_EX_TOPMOST,
};

/// 供独立低级键盘钩子线程无锁读取的 QuickSwitch 打开状态与搜索锁定状态
pub static QUICK_SWITCH_IS_OPEN: AtomicBool = AtomicBool::new(false);
pub static QUICK_SWITCH_SEARCH_LOCKED: AtomicBool = AtomicBool::new(false);
pub static QUICK_SWITCH_HAS_QUERY: AtomicBool = AtomicBool::new(false);
static QS_HOST_BOUNDS_MSG: AtomicU32 = AtomicU32::new(0);

const MIN_WIN_W_DIP: f32 = 580.0;
const MIN_WIN_H_DIP: f32 = 340.0;
/// 键盘导航/开窗后阻断静默鼠标悬停抢选的防抖时间窗（毫秒）
const QS_HOVER_GUARD_MS: u128 = 250;
/// 触发鼠标悬停接管选中项所需的最小物理光标位移（像素）
const QS_HOVER_MIN_MOVE_PX: i32 = 4;
/// 事件驱动真 MRU 前景栈最大容量（免疫 WS_EX_TOPMOST 置顶窗打乱 Z-Order）
const MAX_MRU_HISTORY: usize = 64;
/// 极速乒乓切窗 (A <-> B) 提交后的前景态宽限窗（毫秒）：
/// 防止 UWP / 跨进程异步切前台尚未落稳前用户再次轻点 Alt+Tab 时读到旧前景导致原地踏步。
const COMMIT_FG_GRACE_MS: u128 = 120;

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
pub(crate) fn resolve_quick_switch_preview_norm_rect(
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
pub(crate) const fn is_jis_hankaku_zenkaku_conflict(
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
pub(crate) fn update_mru_stack(mru: &mut Vec<isize>, hwnd_raw: isize) {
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
pub(crate) fn sort_entries_by_mru<T>(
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
pub(crate) fn resolve_initial_alt_tab_index(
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
pub(crate) fn should_accept_mouse_hover_select(
    last_keyboard_nav_at: Option<Instant>,
    last_cursor: Option<(i32, i32)>,
    current_cursor: (i32, i32),
    now: Instant,
) -> bool {
    if let Some(nav_at) = last_keyboard_nav_at {
        if now.saturating_duration_since(nav_at).as_millis() < QS_HOVER_GUARD_MS {
            return false;
        }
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
pub(crate) fn should_dismiss_on_focus_loss(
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
pub(crate) fn should_refocus_quick_switch_on_transient_focus_loss(
    search_mode: bool,
    alt_physically_held: bool,
    mouse_button_down: bool,
) -> bool {
    search_mode && alt_physically_held && !mouse_button_down
}

fn host_bounds_msg_id() -> u32 {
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
enum SwitchScope {
    GlobalAll,
    SameApp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowActionKind {
    Minimize,
    Close,
    Kill,
}

/// 进程强身份标识（参考 AltTabio ProcessIdentity，防止 PID 复用误杀无辜进程）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProcessIdentity {
    pid: u32,
    started_at: u64,
}

impl ProcessIdentity {
    fn capture(pid: u32) -> Self {
        Self {
            pid,
            started_at: query_process_creation_time(pid),
        }
    }

    fn verify_live(self, hwnd: HWND) -> bool {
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

#[derive(Debug, Clone)]
struct SwitchEntry {
    info: WindowInfo,
    identity: ProcessIdentity,
    is_tray_hidden: bool,
    score: i32,
}

/// 判断类名是否为 Windows 10/11 壳层过渡窗口或原生 Alt+Tab 切换器
///（ForegroundStaging / MultitaskingViewFrame / TaskSwitcherWnd / TaskSwitcherOverlayWnd / XamlExplorerHostIslandWindow），
/// 避免这些瞬态系统壳层句柄污染 MRU 历史栈、误触发外部点击关闭或误发 0xE8 菜单抑制掩码。
#[inline]
pub(crate) fn is_transient_shell_staging_class(class_name: &str) -> bool {
    crate::core::win_utils::is_windows_native_task_switcher_window(class_name, None)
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

pub struct QuickSwitchManager {
    icon_cache: HashMap<isize, (u32, u32, Vec<u8>)>,
    all_entries: Vec<SwitchEntry>,
    filtered: Vec<SwitchEntry>,
    selected_index: usize,
    search_query: String,
    search_mode: bool,
    opened_via_alt_tab: bool,
    scope: SwitchScope,
    scope_app_label: String,
    open: bool,
    /// 延迟显窗期标记（120ms 窗口内仅锁定真 MRU 目标不弹窗不抽图标，轻点 Alt+Tab <5ms 零闪屏直切）
    pending_reveal: bool,
    /// 当前活跃会话的单调递增代次令牌（与 ui_slint 共享校验，彻底消除冷创建延迟显窗抢焦乱序）
    session_gen: u64,
    /// Alt 释放防卡死看门狗连续抬起帧计数
    alt_up_watchdog_ticks: u8,
    opened_at: Option<Instant>,
    last_keyboard_nav_at: Option<Instant>,
    last_hover_cursor: Option<(i32, i32)>,
    window_rect: RectI,
    card_dpi: u32,
    list_width_ratio: f32,
    preview_desktop_pos_override: Option<bool>,
    monitors_snapshot: Vec<MonitorInfo>,
    active_mon_snapshot: Option<MonitorInfo>,
    /// 事件驱动真 MRU 前景历史栈（最新在前，免疫 TopMost 窗口打乱 Z-Order）
    mru_history: Vec<isize>,
    last_committed_hwnd: isize,
    last_committed_at: Option<Instant>,
}

impl QuickSwitchManager {
    pub fn new(_control_hwnd: HWND) -> Self {
        Self {
            icon_cache: HashMap::new(),
            all_entries: Vec::new(),
            filtered: Vec::new(),
            selected_index: 0,
            search_query: String::new(),
            search_mode: false,
            opened_via_alt_tab: false,
            scope: SwitchScope::GlobalAll,
            scope_app_label: String::new(),
            open: false,
            pending_reveal: false,
            session_gen: 0,
            alt_up_watchdog_ticks: 0,
            opened_at: None,
            last_keyboard_nav_at: None,
            last_hover_cursor: None,
            window_rect: RectI::from_xywh(200, 140, 1080, 620),
            card_dpi: 96,
            list_width_ratio: 0.30,
            preview_desktop_pos_override: None,
            monitors_snapshot: Vec::new(),
            active_mon_snapshot: None,
            mru_history: Vec::with_capacity(MAX_MRU_HISTORY),
            last_committed_hwnd: 0,
            last_committed_at: None,
        }
    }

    /// 启动时用当前前台窗口预热 MRU 栈首位
    pub fn seed_initial_mru(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        self.record_foreground_hwnd(fg);
    }

    /// 记录 EVENT_SYSTEM_FOREGROUND 真实前景切换（忽略 WindowKit 自身窗口，规范化至 GA_ROOT 顶层窗）
    pub fn record_foreground_hwnd(&mut self, hwnd: HWND) {
        if hwnd.0.is_null() {
            return;
        }
        let root = unsafe {
            let r = GetAncestor(hwnd, GA_ROOT);
            if r.0.is_null() { hwnd } else { r }
        };
        let mut pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(root, Some(&mut pid));
            if pid == 0 || pid == GetCurrentProcessId() {
                return;
            }
        }
        let cls = get_window_class_name(root);
        if is_transient_shell_staging_class(&cls) {
            return;
        }
        update_mru_stack(&mut self.mru_history, root.0 as isize);
    }

    /// 收到外部真实用户窗口切换（EVENT_SYSTEM_FOREGROUND）时：若零抢焦导航面板正打开且用户点击了外部窗口，顺滑收起面板
    pub fn on_external_foreground_changed(&mut self, hwnd: HWND, trace_id: &str) -> bool {
        if !self.is_visible() || hwnd.0.is_null() {
            return false;
        }
        let root = unsafe {
            let r = GetAncestor(hwnd, GA_ROOT);
            if r.0.is_null() { hwnd } else { r }
        };
        let mut pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(root, Some(&mut pid));
            if pid == 0 || pid == GetCurrentProcessId() {
                return false;
            }
        }
        let cls = get_window_class_name(root);
        if is_transient_shell_staging_class(&cls) {
            return false;
        }
        let elapsed = self
            .opened_at
            .map(|t| t.elapsed().as_millis())
            .unwrap_or(u128::MAX);
        if elapsed < 220 {
            return false;
        }
        let mouse_down = unsafe {
            ((GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0)
        };
        let alt_held = unsafe {
            ((GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_LMENU.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_RMENU.0 as i32) as u16 & 0x8000) != 0)
        } || crate::is_phys_alt_held();
        if mouse_down || !alt_held || self.search_mode {
            wk_debug!(
                trace_id,
                "quickSwitch",
                "closing QuickSwitch on external foreground switch hwnd=0x{:x} cls={} elapsed={}ms mouse_down={} alt_held={}",
                root.0 as isize,
                cls,
                elapsed,
                mouse_down,
                alt_held
            );
            self.close_and_release(trace_id);
            return true;
        }
        false
    }

    /// 零抢焦模式下点击面板外部空白/桌面时立即取消关闭（面板内部点击交给 Slint TouchArea 处理）
    pub fn handle_outside_mouse_click(&mut self, x: i32, y: i32, trace_id: &str) -> bool {
        if !self.is_visible() {
            return false;
        }
        let r = self.window_rect;
        if x >= r.left && x < r.right && y >= r.top && y < r.bottom {
            return false;
        }
        wk_debug!(
            trace_id,
            "quickSwitch",
            "closing QuickSwitch on outside click ({},{}) rect=({},{},{},{})",
            x,
            y,
            r.left,
            r.top,
            r.right,
            r.bottom
        );
        self.close_and_release(trace_id);
        true
    }

    /// 窗口销毁时从 MRU 历史移除，防止旧 HWND 句柄复用误排前
    pub fn on_window_destroyed(&mut self, hwnd: HWND) {
        let raw = hwnd.0 as isize;
        if raw != 0 {
            self.mru_history.retain(|&h| h != raw);
            if self.last_committed_hwnd == raw {
                self.last_committed_hwnd = 0;
                self.last_committed_at = None;
            }
        }
    }

    fn record_committed_target(&mut self, target_raw: isize) {
        if target_raw != 0 {
            update_mru_stack(&mut self.mru_history, target_raw);
            self.last_committed_hwnd = target_raw;
            self.last_committed_at = Some(Instant::now());
        }
    }

    fn resolve_effective_foreground_raw(&self) -> isize {
        let fg = unsafe { GetForegroundWindow() };
        let fg_root = if !fg.0.is_null() {
            let r = unsafe { GetAncestor(fg, GA_ROOT) };
            let chosen = if r.0.is_null() { fg } else { r };
            let mut pid = 0u32;
            unsafe {
                let _ = GetWindowThreadProcessId(chosen, Some(&mut pid));
                if pid != 0 && pid != GetCurrentProcessId() {
                    chosen.0 as isize
                } else {
                    0
                }
            }
        } else {
            0
        };
        if self.last_committed_hwnd != 0 {
            if let Some(t) = self.last_committed_at {
                if t.elapsed().as_millis() <= COMMIT_FG_GRACE_MS
                    && unsafe { IsWindow(Some(HWND(self.last_committed_hwnd as *mut c_void))).as_bool() }
                {
                    // 极速乒乓期（<120ms）：若系统前景尚未完成异步切换，以刚提交目标为有效前景，确保二连敲稳切回原窗
                    if fg_root == 0 || fg_root != self.last_committed_hwnd {
                        return self.last_committed_hwnd;
                    }
                }
            }
        }
        fg_root
    }

    /// 刷新键盘导航时间戳与当前物理光标坐标，彻底阻断静止/微抖鼠标把 Tab 切项抢回第 1 行
    fn mark_keyboard_navigation(&mut self) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            self.last_hover_cursor = Some((pt.x, pt.y));
        }
        self.last_keyboard_nav_at = Some(Instant::now());
    }

    pub fn set_control_hwnd(&mut self, _hwnd: HWND) {}

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// 面板是否已真正呈现到屏幕上（PendingReveal 延迟显窗期为 false）
    pub fn is_visible(&self) -> bool {
        self.open && !self.pending_reveal
    }

    /// 是否处于 120ms 延迟显窗期（轻点 Alt+Tab 零闪屏直切态）
    pub fn is_pending_reveal(&self) -> bool {
        self.open && self.pending_reveal
    }

    pub fn has_active_animation(&self) -> bool {
        // 仅在 Alt+Tab 非搜索锁定态活跃期间启用 12ms 极轻量 Alt 释放防卡死看门狗，关闭瞬间即停表保持静止 0% CPU
        self.open && self.opened_via_alt_tab && !self.search_mode
    }

    /// 极轻量 Alt 释放防卡死看门狗：若物理 Alt 抬起事件被安全桌面/UAC/壳层意外吞噬，
    /// 连续 4 帧（≈48ms）确认物理 Alt 已释放即自愈清理残留位并自动提交切窗，物理杜绝卡死！
    pub fn tick_alt_release_watchdog(&mut self) -> QuickSwitchDelegatedAction {
        if !self.open || !self.opened_via_alt_tab || self.search_mode {
            self.alt_up_watchdog_ticks = 0;
            return QuickSwitchDelegatedAction::None;
        }
        let elapsed = self
            .opened_at
            .map(|t| t.elapsed().as_millis())
            .unwrap_or(0);
        let async_alt_down = unsafe {
            ((GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_LMENU.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_RMENU.0 as i32) as u16 & 0x8000) != 0)
        };
        let (should_commit, next_ticks) = should_auto_commit_stale_alt_release(
            self.opened_via_alt_tab,
            self.search_mode,
            elapsed,
            async_alt_down,
            self.alt_up_watchdog_ticks,
        );
        self.alt_up_watchdog_ticks = next_ticks;
        if should_commit {
            let trace_id = crate::core::logger::next_trace_id("qs");
            crate::clear_stale_phys_alt_bits();
            wk_debug!(
                &trace_id,
                "quickSwitch",
                "auto-committed QuickSwitch via Alt-up watchdog (elapsed={}ms pending={} {})",
                elapsed,
                self.pending_reveal,
                crate::format_recent_hook_diag(12)
            );
            return self.on_alt_released(&trace_id);
        }
        QuickSwitchDelegatedAction::None
    }

    pub fn tick_animation(
        &mut self,
        _cfg: &WindowKitConfig,
        _gfx: Option<&SharedGraphics>,
    ) -> bool {
        self.has_active_animation()
    }

    fn effective_desktop_preview(&self, cfg: &WindowKitConfig) -> bool {
        self.preview_desktop_pos_override
            .unwrap_or(cfg.quick_switch.preview_in_desktop_position)
    }

    /// 轨道 A：响应全局 Alt+Tab / Alt+Shift+Tab
    /// - 首次触发进入 120ms PendingReveal 轻量态（零闪屏快切 A <-> B）；
    /// - 若 120ms 内用户连续按下第 2 记 Tab，立即步进并秒出完整双栏面板。
    pub fn on_alt_tab_step(
        &mut self,
        reverse: bool,
        tray_windows: &[(HWND, String)],
        cfg: &WindowKitConfig,
        _gfx: Option<&SharedGraphics>,
        trace_id: &str,
    ) {
        if !self.open {
            self.open_card(
                true,
                reverse,
                SwitchScope::GlobalAll,
                true,
                tray_windows,
                cfg,
                trace_id,
            );
        } else if self.pending_reveal {
            self.step_selection_data_only(if reverse { -1 } else { 1 });
            let _ = self.reveal_pending_card(cfg, trace_id);
        } else {
            self.step_selection(if reverse { -1 } else { 1 }, cfg);
            wk_debug!(
                trace_id,
                "quickSwitch",
                "stepped GlobalAll sel={}/{} rev={}",
                self.selected_index,
                self.filtered.len(),
                reverse
            );
        }
    }

    /// 轨道 B：响应同应用切窗 Alt+` / Alt+Shift+`（同样享有 120ms 零闪屏同应用双窗乒乓快切）。
    /// 注：低级键盘钩子在触发前已通过 [`is_jis_hankaku_zenkaku_conflict`] 自动避让日语 IME / JIS 键盘 `Alt+半角/全角`（`VK_OEM_3` / `0xC0`, scan `0x29`）。
    pub fn on_same_app_step(
        &mut self,
        reverse: bool,
        cfg: &WindowKitConfig,
        _gfx: Option<&SharedGraphics>,
        trace_id: &str,
    ) {
        if !self.open {
            self.open_card(true, reverse, SwitchScope::SameApp, true, &[], cfg, trace_id);
        } else if self.pending_reveal {
            self.step_selection_data_only(if reverse { -1 } else { 1 });
            let _ = self.reveal_pending_card(cfg, trace_id);
        } else {
            self.step_selection(if reverse { -1 } else { 1 }, cfg);
            wk_debug!(
                trace_id,
                "quickSwitch",
                "stepped SameApp sel={}/{} rev={}",
                self.selected_index,
                self.filtered.len(),
                reverse
            );
        }
    }

    /// Action 13: 程序化开关 QuickSwitch
    /// - 若通过含 Alt 的自定义热键按住触发：自动识别为 Alt 速切会话（继续按 Tab 选窗，松手自动切换）；
    /// - 若无 Alt（如普通快捷键或点击「立即体验」）：立刻展示面板进入浏览选择态（支持空格/回车单手切换与拼音过滤）。
    pub fn toggle_programmatic(
        &mut self,
        tray_windows: &[(HWND, String)],
        cfg: &WindowKitConfig,
        _gfx: Option<&SharedGraphics>,
        trace_id: &str,
    ) -> bool {
        if self.open {
            self.close_and_release(trace_id);
            true
        } else {
            let alt_held = unsafe { (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };
            self.open_card(
                alt_held,
                false,
                SwitchScope::GlobalAll,
                false,
                tray_windows,
                cfg,
                trace_id,
            );
            false
        }
    }

    /// 主题或强调色热变更时实时同步已打开的卡片
    pub fn refresh_theme_if_open(&self, cfg: &WindowKitConfig) {
        if self.is_visible() {
            self.push_to_slint(cfg, false, true);
        }
    }

    /// 多屏拔插/分辨率改变自愈
    pub fn on_topology_changed(&mut self, cfg: &WindowKitConfig, _gfx: Option<&SharedGraphics>) {
        if !self.is_visible() {
            return;
        }
        self.monitors_snapshot = enumerate_monitors();
        let safe = ensure_window_rect_on_live_monitors(
            &cfg.quick_switch.custom_monitor_id,
            cfg.quick_switch.custom_rel_rect,
            self.window_rect.width(),
            self.window_rect.height(),
            self.monitors_snapshot.first(),
            &self.monitors_snapshot,
        );
        self.window_rect = safe;
        self.push_to_slint(cfg, true, false);
    }

    /// 同步搜索锁定态与查询非空态至原子变量及 64B 跨进程共享协调区
    fn sync_hook_search_flags(&self) {
        QUICK_SWITCH_SEARCH_LOCKED.store(self.open && self.search_mode, Ordering::Release);
        QUICK_SWITCH_HAS_QUERY.store(
            self.open && !self.search_query.is_empty(),
            Ordering::Release,
        );
        input_coherence::set_quick_switch_flags(self.open, self.search_mode);
    }

    /// 响应 Alt 键抬起：若未进入搜索/浏览锁定态且由 Alt+Tab 或 Alt+` 打开，立即切换目标窗口
    pub fn on_alt_released(&mut self, trace_id: &str) -> QuickSwitchDelegatedAction {
        if !self.open || !self.opened_via_alt_tab || self.search_mode {
            wk_debug!(
                trace_id,
                "quickSwitch",
                "alt released ignored (open={} pending={} via_alt_tab={} search_mode={})",
                self.open,
                self.pending_reveal,
                self.opened_via_alt_tab,
                self.search_mode
            );
            return QuickSwitchDelegatedAction::None;
        }
        self.commit_selected_and_close(trace_id)
    }

    /// 接收来自独立低级键盘钩子线程的直通快捷按键（0 焦点竞争，彻底消灭 1-9、空格单手切窗与按住 Alt 搜索失灵）
    pub fn handle_hook_key(
        &mut self,
        vk: u16,
        mod_mask: u32,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) -> QuickSwitchDelegatedAction {
        if !self.open {
            return QuickSwitchDelegatedAction::None;
        }
        let alt = (mod_mask & 1) != 0;
        let ctrl = (mod_mask & 2) != 0;
        let shift = (mod_mask & 4) != 0;

        // 1. 编号 1-9 直达（主键盘 0x31..=0x39 与小键盘 0x61..=0x69；PendingReveal 期亦可零闪屏直达）
        let digit = if (0x31..=0x39).contains(&vk) {
            Some((vk - 0x30) as usize)
        } else if (0x61..=0x69).contains(&vk) {
            Some((vk - 0x60) as usize)
        } else {
            None
        };
        if let Some(d) = digit {
            if alt || ctrl || self.search_query.is_empty() {
                if d >= 1 && d - 1 < self.filtered.len() {
                    self.selected_index = d - 1;
                    return self.commit_selected_and_close(trace_id);
                }
            }
            return QuickSwitchDelegatedAction::None;
        }

        // 2. 导航 / 确认 / 取消
        match vk {
            0x09 /* VK_TAB */ => {
                if self.pending_reveal {
                    self.step_selection_data_only(if shift { -1 } else { 1 });
                    let _ = self.reveal_pending_card(cfg, trace_id);
                } else {
                    self.step_selection(if shift { -1 } else { 1 }, cfg);
                }
                return QuickSwitchDelegatedAction::None;
            }
            0x26 /* VK_UP */ => {
                if self.pending_reveal {
                    self.step_selection_data_only(-1);
                    let _ = self.reveal_pending_card(cfg, trace_id);
                } else {
                    self.step_selection(-1, cfg);
                }
                return QuickSwitchDelegatedAction::None;
            }
            0x28 /* VK_DOWN */ => {
                if self.pending_reveal {
                    self.step_selection_data_only(1);
                    let _ = self.reveal_pending_card(cfg, trace_id);
                } else {
                    self.step_selection(1, cfg);
                }
                return QuickSwitchDelegatedAction::None;
            }
            0x0D /* VK_RETURN */ => {
                return self.commit_selected_and_close(trace_id);
            }
            0x20 /* VK_SPACE */ => {
                // 窗口选择态（无输入词）或按住 Alt 浏览态：空格直接确认切窗，实现左手单手流畅操作！
                if alt || self.search_query.is_empty() {
                    return self.commit_selected_and_close(trace_id);
                }
                return QuickSwitchDelegatedAction::None;
            }
            0x1B /* VK_ESCAPE */ => {
                if !self.search_query.is_empty() {
                    self.search_query.clear();
                    self.apply_filter(cfg);
                    self.sync_hook_search_flags();
                    self.mark_keyboard_navigation();
                    if self.is_visible() {
                        self.push_to_slint(cfg, false, true);
                    }
                    return QuickSwitchDelegatedAction::None;
                }
                self.close_and_release(trace_id);
                return QuickSwitchDelegatedAction::Closed;
            }
            0x08 /* VK_BACK */ => {
                if !self.search_query.is_empty() {
                    self.search_query.pop();
                    self.search_mode = true;
                    self.apply_filter(cfg);
                    self.sync_hook_search_flags();
                    self.mark_keyboard_navigation();
                    if self.pending_reveal {
                        let _ = self.reveal_pending_card(cfg, trace_id);
                    } else {
                        self.push_to_slint(cfg, false, true);
                    }
                    focus_quick_switch_search(self.session_gen);
                }
                return QuickSwitchDelegatedAction::None;
            }
            0xBF /* VK_OEM_2 '/' */ => {
                // 按住 Alt 时敲 /：立即锁定搜索模式、显现面板并强聚焦输入框，松手继续打中文/拼音！
                self.search_mode = true;
                self.sync_hook_search_flags();
                if self.pending_reveal {
                    let _ = self.reveal_pending_card(cfg, trace_id);
                } else {
                    self.push_to_slint(cfg, false, false);
                }
                focus_quick_switch_search(self.session_gen);
                return QuickSwitchDelegatedAction::None;
            }
            _ => {}
        }

        // 3. 按住 Alt 或未聚焦搜索框时直接敲字母 A-Z：无缝进入锁定搜索态并写入首字母立即过滤！
        if !ctrl && (0x41..=0x5A).contains(&vk) {
            let ch = if shift {
                (vk as u8) as char
            } else {
                ((vk as u8) + 32) as char
            };
            self.search_mode = true;
            if self.search_query.chars().count() < 48 {
                self.search_query.push(ch);
            }
            self.apply_filter(cfg);
            self.sync_hook_search_flags();
            self.mark_keyboard_navigation();
            if self.pending_reveal {
                let _ = self.reveal_pending_card(cfg, trace_id);
            } else {
                self.push_to_slint(cfg, false, true);
            }
            focus_quick_switch_search(self.session_gen);
        }
        QuickSwitchDelegatedAction::None
    }

    /// 处理 Slint QuickSwitchWindow 回传的全部键盘/鼠标/拖缩事件
    pub fn handle_slint_event(
        &mut self,
        ev: &SlintUiEvent,
        cfg: &mut WindowKitConfig,
        config_dir: &Path,
        trace_id: &str,
    ) -> QuickSwitchDelegatedAction {
        if !self.open {
            return QuickSwitchDelegatedAction::None;
        }
        match ev {
            SlintUiEvent::QsSelectRow(idx) => {
                let mut pt = POINT::default();
                let cur_cursor = if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    (pt.x, pt.y)
                } else {
                    self.last_hover_cursor.unwrap_or((0, 0))
                };
                if !should_accept_mouse_hover_select(
                    self.last_keyboard_nav_at,
                    self.last_hover_cursor,
                    cur_cursor,
                    Instant::now(),
                ) {
                    return QuickSwitchDelegatedAction::None;
                }
                // 鼠标发生真实位移并越过防抖期 -> 交还给鼠标平滑浏览，后续跨行无粘滞
                self.last_keyboard_nav_at = None;
                self.last_hover_cursor = None;
                let uidx = (*idx).max(0) as usize;
                if uidx < self.filtered.len() && uidx != self.selected_index {
                    self.selected_index = uidx;
                    self.push_to_slint(cfg, false, false);
                }
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsActivateRow(idx) => {
                let uidx = (*idx).max(0) as usize;
                if uidx < self.filtered.len() {
                    self.selected_index = uidx;
                    return self.commit_selected_and_close(trace_id);
                }
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsCloseRow(idx) => {
                let uidx = (*idx).max(0) as usize;
                self.search_mode = true;
                self.sync_hook_search_flags();
                self.execute_row_action_on_index(uidx, RowActionKind::Close, cfg, trace_id);
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsFilterChanged(text) => {
                self.search_mode = true;
                self.search_query = text.chars().take(48).collect();
                self.apply_filter(cfg);
                self.sync_hook_search_flags();
                self.mark_keyboard_navigation();
                self.push_to_slint(cfg, false, true);
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsClearFilter => {
                self.search_query.clear();
                self.apply_filter(cfg);
                self.sync_hook_search_flags();
                self.mark_keyboard_navigation();
                self.push_to_slint(cfg, false, true);
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsSearchEngaged => {
                self.search_mode = true;
                self.alt_up_watchdog_ticks = 0;
                self.sync_hook_search_flags();
                self.push_to_slint(cfg, false, false);
                focus_quick_switch_search(self.session_gen);
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsAction(act) => {
                self.search_mode = true;
                self.sync_hook_search_flags();
                match act.as_str() {
                    "close" => {
                        self.execute_row_action_on_index(
                            self.selected_index,
                            RowActionKind::Close,
                            cfg,
                            trace_id,
                        );
                        QuickSwitchDelegatedAction::None
                    }
                    "minimize" => {
                        self.execute_row_action_on_index(
                            self.selected_index,
                            RowActionKind::Minimize,
                            cfg,
                            trace_id,
                        );
                        QuickSwitchDelegatedAction::None
                    }
                    "maximize" => {
                        self.show_cmd_selected(SW_MAXIMIZE, cfg);
                        QuickSwitchDelegatedAction::None
                    }
                    "restore" => {
                        self.show_cmd_selected(SW_RESTORE, cfg);
                        QuickSwitchDelegatedAction::None
                    }
                    "kill" => {
                        self.execute_row_action_on_index(
                            self.selected_index,
                            RowActionKind::Kill,
                            cfg,
                            trace_id,
                        );
                        QuickSwitchDelegatedAction::None
                    }
                    "new" => {
                        self.launch_new_instance_selected(trace_id);
                        QuickSwitchDelegatedAction::None
                    }
                    "pin" => {
                        if let Some(entry) = self.filtered.get(self.selected_index) {
                            if !entry.is_tray_hidden {
                                return QuickSwitchDelegatedAction::TogglePinWindow(
                                    entry.info.hwnd.0 as isize,
                                );
                            }
                        }
                        QuickSwitchDelegatedAction::None
                    }
                    "zone" => {
                        if let Some(entry) = self.filtered.get(self.selected_index) {
                            if !entry.is_tray_hidden {
                                return QuickSwitchDelegatedAction::MoveWindowToNextZone(
                                    entry.info.hwnd.0 as isize,
                                );
                            }
                        }
                        QuickSwitchDelegatedAction::None
                    }
                    "tray" => {
                        if let Some(entry) = self.filtered.get(self.selected_index).cloned() {
                            if entry.is_tray_hidden {
                                let raw = entry.info.hwnd.0 as isize;
                                self.close_and_release(trace_id);
                                return QuickSwitchDelegatedAction::RestoreTrayWindowAndClose(raw);
                            } else {
                                let hwnd_raw = entry.info.hwnd.0 as isize;
                                self.all_entries
                                    .retain(|e| e.info.hwnd.0 as isize != hwnd_raw);
                                self.apply_filter(cfg);
                                self.push_to_slint(cfg, false, true);
                                return QuickSwitchDelegatedAction::MinimizeWindowToTray(hwnd_raw);
                            }
                        }
                        QuickSwitchDelegatedAction::None
                    }
                    "toggle_desktop_preview" => {
                        let next = !self.effective_desktop_preview(cfg);
                        self.preview_desktop_pos_override = Some(next);
                        cfg.quick_switch.preview_in_desktop_position = next;
                        self.push_to_slint(cfg, false, false);
                        QuickSwitchDelegatedAction::None
                    }
                    _ => QuickSwitchDelegatedAction::None,
                }
            }
            SlintUiEvent::QsKeyCommand { key, shift } => match key.as_str() {
                "up" => {
                    self.step_selection(-1, cfg);
                    QuickSwitchDelegatedAction::None
                }
                "down" => {
                    self.step_selection(1, cfg);
                    QuickSwitchDelegatedAction::None
                }
                "tab" => {
                    self.step_selection(if *shift { -1 } else { 1 }, cfg);
                    QuickSwitchDelegatedAction::None
                }
                "enter" | "space" => self.commit_selected_and_close(trace_id),
                "escape" => {
                    if !self.search_query.is_empty() {
                        self.search_query.clear();
                        self.apply_filter(cfg);
                        self.mark_keyboard_navigation();
                        self.push_to_slint(cfg, false, true);
                        QuickSwitchDelegatedAction::None
                    } else {
                        self.close_and_release(trace_id);
                        QuickSwitchDelegatedAction::Closed
                    }
                }
                k if k.starts_with("digit_") => {
                    if let Ok(d) = k[6..].parse::<usize>() {
                        if (1..=9).contains(&d) && d - 1 < self.filtered.len() {
                            self.selected_index = d - 1;
                            return self.commit_selected_and_close(trace_id);
                        }
                    }
                    QuickSwitchDelegatedAction::None
                }
                _ => QuickSwitchDelegatedAction::None,
            },
            SlintUiEvent::QsDismissed => {
                let elapsed = self
                    .opened_at
                    .map(|t| t.elapsed().as_millis())
                    .unwrap_or(u128::MAX);
                let alt_held = unsafe { (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 }
                    || crate::is_phys_alt_held();
                let mouse_down = unsafe {
                    ((GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0)
                        || ((GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0)
                };
                let fg = unsafe { GetForegroundWindow() };
                let fg_cls = if !fg.0.is_null() {
                    get_window_class_name(fg)
                } else {
                    String::from("NULL")
                };
                let (fg_pid, fg_proc, _) = if !fg.0.is_null() {
                    get_window_process_info(fg)
                } else {
                    (0, String::from("none"), String::new())
                };
                let hook_diag = crate::format_recent_hook_diag(12);
                if !should_dismiss_on_focus_loss(
                    elapsed,
                    self.opened_via_alt_tab,
                    self.search_mode,
                    alt_held,
                    mouse_down,
                ) {
                    wk_debug!(
                        trace_id,
                        "quickSwitch",
                        "ignored transient focus loss while Alt held (elapsed={}ms fg=0x{:x} cls={} proc={}({}) {})",
                        elapsed,
                        fg.0 as isize,
                        fg_cls,
                        fg_proc,
                        fg_pid,
                        hook_diag
                    );
                    if should_refocus_quick_switch_on_transient_focus_loss(
                        self.search_mode,
                        alt_held,
                        mouse_down,
                    ) {
                        focus_quick_switch_search(self.session_gen);
                    }
                    return QuickSwitchDelegatedAction::None;
                }
                wk_debug!(
                    trace_id,
                    "quickSwitch",
                    "dismissing QuickSwitch on focus loss (elapsed={}ms alt_held={} mouse_down={} search_mode={} fg=0x{:x} cls={} proc={}({}) {})",
                    elapsed,
                    alt_held,
                    mouse_down,
                    self.search_mode,
                    fg.0 as isize,
                    fg_cls,
                    fg_proc,
                    fg_pid,
                    hook_diag
                );
                self.close_and_release(trace_id);
                QuickSwitchDelegatedAction::Closed
            }
            SlintUiEvent::QsBoundsChanged {
                rect,
                list_width_ratio,
            } => {
                self.search_mode = true;
                self.sync_hook_search_flags();
                self.window_rect = *rect;
                self.list_width_ratio = clamp_finite_f32(*list_width_ratio, 0.20, 0.52);
                cfg.quick_switch.list_width_ratio = self.list_width_ratio;
                if cfg.quick_switch.remember_bounds {
                    self.persist_window_bounds(*rect, cfg, config_dir, trace_id);
                }
                QuickSwitchDelegatedAction::None
            }
            _ => QuickSwitchDelegatedAction::None,
        }
    }

    fn show_cmd_selected(
        &mut self,
        cmd: windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD,
        cfg: &WindowKitConfig,
    ) {
        let Some(entry) = self.filtered.get(self.selected_index).cloned() else {
            return;
        };
        if entry.is_tray_hidden || !entry.identity.verify_live(entry.info.hwnd) {
            return;
        }
        unsafe {
            let _ = ShowWindowAsync(entry.info.hwnd, cmd);
        }
        for e in &mut self.all_entries {
            if e.info.hwnd == entry.info.hwnd {
                if cmd == SW_MAXIMIZE {
                    e.info.is_maximized = true;
                    e.info.is_minimized = false;
                } else if cmd == SW_RESTORE {
                    e.info.is_maximized = false;
                    e.info.is_minimized = false;
                } else if cmd == SW_MINIMIZE {
                    e.info.is_minimized = true;
                }
            }
        }
        self.apply_filter(cfg);
        self.push_to_slint(cfg, false, true);
    }

    fn launch_new_instance_selected(&self, trace_id: &str) {
        let Some(entry) = self.filtered.get(self.selected_index) else {
            return;
        };
        if entry.info.exe_path.trim().is_empty() {
            return;
        }
        let ok = spawn_process_with_elevation_policy(&entry.info.exe_path, "", "", false);
        wk_info!(
            trace_id,
            "quickSwitch",
            "F9 launch new instance exe='{}' ok={}",
            entry.info.exe_path,
            ok
        );
    }

    fn execute_row_action_on_index(
        &mut self,
        idx: usize,
        kind: RowActionKind,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) {
        let Some(entry) = self.filtered.get(idx).cloned() else {
            return;
        };
        if entry.is_tray_hidden {
            return;
        }
        if kind == RowActionKind::Kill && !entry.identity.verify_live(entry.info.hwnd) {
            return;
        }
        match kind {
            RowActionKind::Minimize => minimize_window_async(entry.info.hwnd),
            RowActionKind::Close => close_window_async(entry.info.hwnd),
            RowActionKind::Kill => {
                let _ = kill_window_process_safe(entry.info.hwnd);
            }
        }
        if matches!(kind, RowActionKind::Close | RowActionKind::Kill) {
            self.all_entries.retain(|e| e.info.hwnd != entry.info.hwnd);
        } else {
            for e in &mut self.all_entries {
                if e.info.hwnd == entry.info.hwnd {
                    e.info.is_minimized = true;
                }
            }
            if !cfg.quick_switch.include_minimized {
                self.all_entries.retain(|e| e.info.hwnd != entry.info.hwnd);
            }
        }
        self.apply_filter(cfg);
        self.push_to_slint(cfg, false, true);
        wk_info!(
            trace_id,
            "quickSwitch",
            "executed row action {:?} on hwnd=0x{:x}",
            kind,
            entry.info.hwnd.0 as isize
        );
    }

    fn open_card(
        &mut self,
        via_alt_tab: bool,
        reverse: bool,
        scope: SwitchScope,
        defer_reveal: bool,
        tray_windows: &[(HWND, String)],
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) {
        let effective_fg_raw = self.resolve_effective_foreground_raw();
        if effective_fg_raw != 0 {
            update_mru_stack(&mut self.mru_history, effective_fg_raw);
        }

        let monitors = enumerate_monitors();
        self.monitors_snapshot = monitors.clone();
        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let active_mon = monitor_for_point(cursor.x, cursor.y, &monitors)
            .or_else(|| monitors.first().cloned());
        self.active_mon_snapshot = active_mon.clone();

        let include_min = match scope {
            SwitchScope::SameApp => true,
            SwitchScope::GlobalAll => cfg.quick_switch.include_minimized,
        };
        let mut raw_windows = enumerate_user_windows(include_min, &cfg.excluded_apps);

        if cfg.quick_switch.current_desktop_only {
            let mut vd_filter = VirtualDesktopFilter::new();
            raw_windows.retain(|w| vd_filter.is_on_current_desktop(w.hwnd));
        }

        // 按事件驱动真 MRU 前景栈重排：当前前景恒居 0 位、上一真实活动窗恒居 1 位，彻底免疫 TopMost 置顶窗挤占！
        sort_entries_by_mru(&mut raw_windows, &self.mru_history, effective_fg_raw, |w| {
            w.hwnd.0 as isize
        });

        self.scope = scope;
        self.scope_app_label.clear();
        if scope == SwitchScope::SameApp {
            let fg = if effective_fg_raw != 0 {
                HWND(effective_fg_raw as *mut c_void)
            } else {
                unsafe { GetForegroundWindow() }
            };
            let (_, fg_proc, fg_exe) = get_window_process_info(fg);
            let target_proc = fg_proc.to_ascii_lowercase();
            let target_exe = fg_exe.to_ascii_lowercase();
            if target_proc.is_empty() && target_exe.is_empty() {
                input_coherence::set_quick_switch_flags(false, false);
                return;
            }
            self.scope_app_label = fg_proc;
            raw_windows.retain(|w| {
                (!target_exe.is_empty() && w.exe_path.to_ascii_lowercase() == target_exe)
                    || (!target_proc.is_empty()
                        && w.process_name.to_ascii_lowercase() == target_proc)
            });
            if raw_windows.len() < 2 {
                wk_debug!(
                    trace_id,
                    "quickSwitch",
                    "same-app switch skipped for '{}' (count={})",
                    self.scope_app_label,
                    raw_windows.len()
                );
                input_coherence::set_quick_switch_flags(false, false);
                return;
            }
        } else if !cfg.quick_switch.show_all_monitors {
            if let Some(m) = &active_mon {
                raw_windows.retain(|w| w.monitor_id == m.id);
            }
        }

        self.all_entries = raw_windows
            .into_iter()
            .map(|info| {
                let identity = ProcessIdentity::capture(info.pid);
                SwitchEntry {
                    info,
                    identity,
                    is_tray_hidden: false,
                    score: 0,
                }
            })
            .collect();

        if scope == SwitchScope::GlobalAll {
            for (thwnd, title) in tray_windows {
                if unsafe { !IsWindow(Some(*thwnd)).as_bool() } {
                    continue;
                }
                let (pid, proc_name, exe_path) = get_window_process_info(*thwnd);
                self.all_entries.push(SwitchEntry {
                    info: WindowInfo {
                        hwnd: *thwnd,
                        pid,
                        title: title.clone(),
                        class_name: String::new(),
                        process_name: proc_name,
                        exe_path,
                        rect: RectI::default(),
                        monitor_id: String::new(),
                        is_maximized: false,
                        is_minimized: true,
                    },
                    identity: ProcessIdentity::capture(pid),
                    is_tray_hidden: true,
                    score: 0,
                });
            }
        }

        self.icon_cache.clear();
        self.search_query.clear();
        self.search_mode = !via_alt_tab;
        self.opened_via_alt_tab = via_alt_tab;
        self.list_width_ratio = clamp_finite_f32(cfg.quick_switch.list_width_ratio, 0.20, 0.52);
        self.apply_filter(cfg);

        if via_alt_tab {
            let hwnds: Vec<isize> = self
                .filtered
                .iter()
                .map(|e| e.info.hwnd.0 as isize)
                .collect();
            self.selected_index =
                resolve_initial_alt_tab_index(&hwnds, effective_fg_raw, reverse);
        } else {
            self.selected_index = 0;
        }

        let now = Instant::now();
        self.session_gen = begin_quick_switch_session();
        self.alt_up_watchdog_ticks = 0;
        self.open = true;
        self.opened_at = Some(now);
        self.last_hover_cursor = Some((cursor.x, cursor.y));
        self.last_keyboard_nav_at = Some(now);
        QUICK_SWITCH_IS_OPEN.store(true, Ordering::Release);

        if defer_reveal && via_alt_tab {
            // 120ms 延迟显窗轻量快切态：跳过 48 窗口图标解码与 Slint 大窗显隐，
            // 若用户轻点 Alt+Tab 松手即在 <5ms 内零闪烁切到目标窗口；按住超时或连按第 2 次 Tab 再瞬出完整面板。
            self.pending_reveal = true;
            self.sync_hook_search_flags();
            wk_debug!(
                trace_id,
                "quickSwitch",
                "entered PendingReveal scope={:?} items={} sel={}",
                scope,
                self.filtered.len(),
                self.selected_index
            );
            return;
        }

        self.pending_reveal = false;
        self.sync_hook_search_flags();
        self.populate_icons_and_show_panel(cfg, trace_id);
    }

    /// 延迟显窗定时器到期或用户连按第 2 记 Tab / 导航 / 入搜时，立即提取图标并呈现双栏预览面板
    pub fn reveal_pending_card(&mut self, cfg: &WindowKitConfig, trace_id: &str) -> bool {
        if !self.open || !self.pending_reveal {
            return false;
        }
        self.pending_reveal = false;
        self.sync_hook_search_flags();
        self.populate_icons_and_show_panel(cfg, trace_id);
        true
    }

    fn populate_icons_and_show_panel(&mut self, cfg: &WindowKitConfig, trace_id: &str) {
        let active_mon = self
            .active_mon_snapshot
            .clone()
            .or_else(|| self.monitors_snapshot.first().cloned());
        let work = active_mon
            .as_ref()
            .map(|m| m.work_rect)
            .unwrap_or(RectI::new(0, 0, 1920, 1040));
        let dpi = active_mon.as_ref().map(|m| m.dpi).unwrap_or(96).max(96);
        let user_scale = active_mon
            .as_ref()
            .map(|m| cfg.user_ui_scale_multiplier(m))
            .unwrap_or(1.0);
        self.card_dpi = dpi;
        let icon_px = compute_icon_target_px_for_dpi(
            ((dpi as f32 * user_scale).round() as u32).max(96),
        );
        let dark_theme = cfg.is_dark_theme();

        // 一次性按当前显示器 DPI 与界面深浅主题提取高清 RGBA8 真彩色图标至会话缓存
        // （全形态覆盖 Win32 / UWP / MSIX 未镀底图标，同 AUMID 多窗口自动复用，关闭卡片即清空归零）
        self.icon_cache.clear();
        let mut packaged_reuse: HashMap<String, (u32, u32, Vec<u8>)> = HashMap::new();
        for entry in self.all_entries.iter().take(48) {
            let key = entry.info.hwnd.0 as isize;
            let aumid = get_window_aumid(entry.info.hwnd).unwrap_or_default();
            let is_uwp = is_uwp_frame_class(&entry.info.class_name);
            if is_uwp && !aumid.is_empty() {
                let reuse_key = aumid.to_ascii_lowercase();
                if let Some(cached) = packaged_reuse.get(&reuse_key) {
                    self.icon_cache.insert(key, cached.clone());
                    continue;
                }
            }
            if let Some(rgba) = extract_window_icon_rgba8_themed(
                entry.info.hwnd,
                &entry.info.exe_path,
                &aumid,
                icon_px,
                dark_theme,
            ) {
                if is_uwp && !aumid.is_empty() {
                    packaged_reuse.insert(aumid.to_ascii_lowercase(), rgba.clone());
                }
                self.icon_cache.insert(key, rgba);
            }
        }

        let scale = active_mon
            .as_ref()
            .map(|m| cfg.effective_ui_scale(m))
            .unwrap_or_else(|| (dpi as f32 / 96.0).max(1.0));

        // 5/8 × 5/8 黄金比例视野（1:1 对标 AltTabio），记住拖缩后跨屏安全恢复
        let default_w = ((work.width() as f32) * (5.0 / 8.0)).round() as i32;
        let default_h = ((work.height() as f32) * (5.0 / 8.0)).round() as i32;
        let desired_w = if cfg.quick_switch.remember_bounds {
            cfg.quick_switch
                .custom_width_dip
                .map(|w| (w * scale).round() as i32)
                .unwrap_or(default_w)
        } else {
            default_w
        };
        let desired_h = if cfg.quick_switch.remember_bounds {
            cfg.quick_switch
                .custom_height_dip
                .map(|h| (h * scale).round() as i32)
                .unwrap_or(default_h)
        } else {
            default_h
        };
        let min_w = (MIN_WIN_W_DIP * scale).round() as i32;
        let min_h = (MIN_WIN_H_DIP * scale).round() as i32;

        let target_rect =
            if cfg.quick_switch.remember_bounds && cfg.quick_switch.custom_rel_rect.is_some() {
                ensure_window_rect_on_live_monitors(
                    &cfg.quick_switch.custom_monitor_id,
                    cfg.quick_switch.custom_rel_rect,
                    desired_w.max(min_w),
                    desired_h.max(min_h),
                    active_mon.as_ref(),
                    &self.monitors_snapshot,
                )
            } else {
                let min_cw = min_w.min(work.width().max(1));
                let min_ch = min_h.min(work.height().max(1));
                let max_cw = (work.width() - 32).max(min_cw);
                let max_ch = (work.height() - 32).max(min_ch);
                let cw = clamp_i32_safe(desired_w, min_cw, max_cw);
                let ch = clamp_i32_safe(desired_h, min_ch, max_ch);
                RectI::from_xywh(
                    work.left + (work.width() - cw) / 2,
                    work.top + (work.height() - ch) / 2,
                    cw,
                    ch,
                )
            };

        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let now = Instant::now();
        self.window_rect = target_rect;
        self.opened_at = Some(now);
        self.last_hover_cursor = Some((cursor.x, cursor.y));
        self.last_keyboard_nav_at = Some(now);

        self.push_to_slint(cfg, true, true);

        wk_info!(
            trace_id,
            "quickSwitch",
            "opened Slint QuickSwitch scope={:?} items={} size={}x{} dpi={}",
            self.scope,
            self.filtered.len(),
            self.window_rect.width(),
            self.window_rect.height(),
            self.card_dpi
        );
    }

    fn push_to_slint(&self, cfg: &WindowKitConfig, reposition_window: bool, items_changed: bool) {
        let lang = cfg.resolved_language();
        let mut rows = if items_changed {
            Vec::with_capacity(self.filtered.len())
        } else {
            Vec::new()
        };
        if items_changed {
            for (idx, entry) in self.filtered.iter().enumerate() {
                let hwnd_raw = entry.info.hwnd.0 as isize;
                let is_pinned = if !entry.is_tray_hidden {
                    let ex = unsafe { GetWindowLongPtrW(entry.info.hwnd, GWL_EXSTYLE) as u32 };
                    (ex & WS_EX_TOPMOST.0) != 0
                } else {
                    false
                };
                let state_badge = if entry.is_tray_hidden {
                    lang.text(UiKey::QsBadgeTray).to_string()
                } else if is_pinned {
                    lang.text(UiKey::QsBadgePin).to_string()
                } else if entry.info.is_minimized {
                    lang.text(UiKey::QsBadgeMin).to_string()
                } else {
                    String::new()
                };
                rows.push(QuickSwitchRowData {
                    index: idx as i32,
                    title: entry.info.title.clone(),
                    app_name: entry.info.process_name.clone(),
                    icon_rgba: self.icon_cache.get(&hwnd_raw).cloned(),
                    number_label: if idx < 9 {
                        (idx + 1).to_string()
                    } else {
                        String::new()
                    },
                    is_minimized: entry.info.is_minimized,
                    is_pinned,
                    is_tray: entry.is_tray_hidden,
                    state_badge,
                });
            }
        }

        let (selected_title, selected_app_name, selected_icon_rgba, selected_is_pinned) =
            if let Some(sel) = self.filtered.get(self.selected_index) {
                let hwnd_raw = sel.info.hwnd.0 as isize;
                let pinned = if !sel.is_tray_hidden {
                    let ex = unsafe { GetWindowLongPtrW(sel.info.hwnd, GWL_EXSTYLE) as u32 };
                    (ex & WS_EX_TOPMOST.0) != 0
                } else {
                    false
                };
                (
                    sel.info.title.clone(),
                    sel.info.process_name.clone(),
                    self.icon_cache.get(&hwnd_raw).cloned(),
                    pinned,
                )
            } else {
                (String::new(), String::new(), None, false)
            };

        let (preview_target_hwnd, preview_target_minimized, preview_target_norm_rect) =
            if let Some(sel) = self.filtered.get(self.selected_index) {
                if sel.is_tray_hidden {
                    (0, true, None)
                } else {
                    let normal_rect = if sel.info.is_minimized {
                        get_window_normal_placement_rect(sel.info.hwnd)
                    } else {
                        None
                    };
                    let fallback_mon = monitor_for_hwnd(sel.info.hwnd, &self.monitors_snapshot);
                    let norm = resolve_quick_switch_preview_norm_rect(
                        sel.info.rect,
                        normal_rect,
                        sel.info.is_minimized,
                        &self.monitors_snapshot,
                        fallback_mon.as_ref(),
                    );
                    (sel.info.hwnd.0 as isize, sel.info.is_minimized, norm)
                }
            } else {
                (0, true, None)
            };

        let ui_scale = self
            .active_mon_snapshot
            .as_ref()
            .map(|m| cfg.user_ui_scale_multiplier(m))
            .unwrap_or(1.0);

        let _ = show_or_update_quick_switch(QuickSwitchViewState {
            session_gen: self.session_gen,
            theme: SlintThemeSpec {
                dark: cfg.is_dark_theme(),
                accent_hex: cfg.accent_color.clone(),
                lang,
                ui_scale,
            },
            window_rect: self.window_rect,
            items: rows,
            items_changed,
            selected_index: self.selected_index as i32,
            selected_title,
            selected_app_name,
            selected_icon_rgba,
            selected_is_pinned,
            filter_text: self.search_query.clone(),
            search_visible: true,
            search_locked: self.search_mode,
            show_numbers: cfg.quick_switch.show_numbers,
            show_app_names: cfg.quick_switch.show_app_names || cfg.quick_switch.show_process_badge,
            compact_list: cfg.quick_switch.compact_density,
            same_app_mode: self.scope == SwitchScope::SameApp,
            scope_title: self.scope_app_label.clone(),
            list_width_ratio: self.list_width_ratio,
            show_live_preview: cfg.quick_switch.show_live_preview,
            preview_in_desktop_position: self.effective_desktop_preview(cfg),
            preview_target_hwnd,
            preview_target_minimized,
            preview_target_norm_rect,
            reposition_window,
        });
    }

    fn persist_window_bounds(
        &mut self,
        rect: RectI,
        cfg: &mut WindowKitConfig,
        config_dir: &Path,
        trace_id: &str,
    ) {
        let monitors = enumerate_monitors();
        let cx = (rect.left + rect.right) / 2;
        let cy = (rect.top + rect.bottom) / 2;
        let Some(mon) = monitor_for_point(cx, cy, &monitors).or_else(|| monitors.first().cloned())
        else {
            return;
        };
        let scale = cfg.effective_ui_scale(&mon);
        cfg.quick_switch.custom_width_dip = Some((rect.width() as f32 / scale).round());
        cfg.quick_switch.custom_height_dip = Some((rect.height() as f32 / scale).round());
        cfg.quick_switch.custom_monitor_id = mon.id.clone();
        cfg.quick_switch.custom_rel_rect =
            NormalizedWorkRect::from_rect_in_work_area(rect, mon.work_rect);
        cfg.quick_switch.list_width_ratio = self.list_width_ratio;
        self.write_bounds_payload_and_notify(cfg, config_dir, trace_id);
    }

    fn write_bounds_payload_and_notify(
        &self,
        cfg: &WindowKitConfig,
        config_dir: &Path,
        trace_id: &str,
    ) {
        let mut root = JsonValue::object();
        if let Some(w) = cfg.quick_switch.custom_width_dip {
            root.insert("customWidthDip", JsonValue::Number(w as f64));
        }
        if let Some(h) = cfg.quick_switch.custom_height_dip {
            root.insert("customHeightDip", JsonValue::Number(h as f64));
        }
        root.insert(
            "listWidthRatio",
            JsonValue::Number(((cfg.quick_switch.list_width_ratio as f64) * 1000.0).round() / 1000.0),
        );
        root.insert(
            "customMonitorId",
            JsonValue::String(cfg.quick_switch.custom_monitor_id.clone()),
        );
        if let Some(rel) = cfg.quick_switch.custom_rel_rect {
            root.insert("customRelRect", rel.to_json());
        }
        let out_path = config_dir.join(FILE_QUICKSWITCH_BOUNDS_RESULT);
        if write_text_file_atomic(&out_path, &root.to_string_pretty()).is_ok() {
            let cls = to_wide(HOST_MESSAGE_WINDOW_CLASS);
            if let Ok(host_hwnd) = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) } {
                if !host_hwnd.0.is_null() {
                    let msg_id = host_bounds_msg_id();
                    if msg_id != 0 {
                        unsafe {
                            let _ = PostMessageW(Some(host_hwnd), msg_id, WPARAM(1), LPARAM(0));
                        }
                    }
                }
            }
            wk_debug!(
                trace_id,
                "quickSwitch",
                "persisted custom bounds -> {}",
                out_path.display()
            );
        }
    }

    fn commit_selected_and_close(&mut self, trace_id: &str) -> QuickSwitchDelegatedAction {
        let target = self.filtered.get(self.selected_index).cloned();
        let was_pending = self.pending_reveal;

        if let Some(entry) = target {
            if entry.is_tray_hidden {
                let raw = entry.info.hwnd.0 as isize;
                self.record_committed_target(raw);
                self.close_and_release(trace_id);
                return QuickSwitchDelegatedAction::RestoreTrayWindowAndClose(raw);
            }
            let target_raw = entry.info.hwnd.0 as isize;
            let proc_name = entry.info.process_name.clone();
            let closing_gen = self.session_gen;
            self.record_committed_target(target_raw);
            self.clear_session_state();
            if was_pending {
                // 延迟显窗期直通快切 (<5ms)：未弹 Slint 窗、未抽图标，直接零闪烁切换目标窗口！
                let ok = activate_window_or_popup(HWND(target_raw as *mut c_void));
                wk_info!(
                    trace_id,
                    "quickSwitch",
                    "committed zero-flicker fast switch to hwnd=0x{:x} proc={} ok={}",
                    target_raw,
                    proc_name,
                    ok
                );
                return QuickSwitchDelegatedAction::Closed;
            }
            // 委托持有前台权的 Slint UI 线程原子化完成「退 TOPMOST -> UWP 双层激活 -> 隐藏 -> 防回弹校验」
            hide_quick_switch_and_activate(target_raw, closing_gen);
            wk_info!(
                trace_id,
                "quickSwitch",
                "committed switch to hwnd=0x{:x} proc={} (atomic UI-thread handoff)",
                target_raw,
                proc_name
            );
            return QuickSwitchDelegatedAction::Closed;
        }
        self.close_and_release(trace_id);
        QuickSwitchDelegatedAction::Closed
    }

    fn clear_session_state(&mut self) {
        invalidate_quick_switch_session(self.session_gen);
        self.session_gen = 0;
        self.alt_up_watchdog_ticks = 0;
        self.icon_cache.clear();
        self.all_entries.clear();
        self.filtered.clear();
        self.search_query.clear();
        self.search_mode = false;
        self.open = false;
        self.pending_reveal = false;
        self.last_keyboard_nav_at = None;
        self.last_hover_cursor = None;
        QUICK_SWITCH_IS_OPEN.store(false, Ordering::Release);
        QUICK_SWITCH_SEARCH_LOCKED.store(false, Ordering::Release);
        QUICK_SWITCH_HAS_QUERY.store(false, Ordering::Release);
        input_coherence::set_quick_switch_flags(false, false);
    }

    pub fn close_and_release(&mut self, trace_id: &str) {
        let was_visible = self.is_visible();
        let closing_gen = self.session_gen;
        self.clear_session_state();
        if was_visible {
            hide_quick_switch(closing_gen);
        }
        wk_debug!(
            trace_id,
            "quickSwitch",
            "closed Slint QuickSwitch (was_visible={}) and released icon cache",
            was_visible
        );
    }

    pub fn destroy(&mut self) {
        self.close_and_release("destroy");
    }

    fn apply_filter(&mut self, cfg: &WindowKitConfig) {
        let mut matched: Vec<SwitchEntry> = Vec::new();
        for e in &self.all_entries {
            if let Some(score) = score_window_match(
                &self.search_query,
                &e.info.title,
                &e.info.process_name,
                cfg.quick_switch.enable_pinyin_search,
            ) {
                let mut cloned = e.clone();
                cloned.score = score;
                matched.push(cloned);
            }
        }
        if !self.search_query.trim().is_empty() {
            matched.sort_by(|a, b| b.score.cmp(&a.score));
        }
        self.filtered = matched;
        if self.filtered.is_empty() {
            self.selected_index = 0;
        } else {
            self.selected_index = self.selected_index.min(self.filtered.len() - 1);
        }
    }

    fn step_selection_data_only(&mut self, delta: i32) {
        if self.filtered.is_empty() {
            return;
        }
        let len = self.filtered.len() as i32;
        self.selected_index = ((self.selected_index as i32 + delta).rem_euclid(len)) as usize;
        self.mark_keyboard_navigation();
    }

    fn step_selection(&mut self, delta: i32, cfg: &WindowKitConfig) {
        if self.filtered.is_empty() {
            return;
        }
        self.step_selection_data_only(delta);
        self.push_to_slint(cfg, false, false);
    }
}

impl Drop for QuickSwitchManager {
    fn drop(&mut self) {
        self.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::WindowKitConfig;
    use std::time::Duration;

    #[test]
    fn quick_switch_hover_guard_blocks_stationary_and_debounces_keyboard_nav() {
        let t0 = Instant::now();
        let origin = (320, 240);

        // 1. 键盘导航后 250ms 防抖窗口内：即使鼠标大跨度移动也拒绝悬停抢选
        assert!(!should_accept_mouse_hover_select(
            Some(t0),
            Some(origin),
            (420, 340),
            t0 + Duration::from_millis(120),
        ));

        // 2. 越过 250ms 后，但光标纹丝不动（悬停在第 1 行）-> 严禁抢回第 1 项
        assert!(!should_accept_mouse_hover_select(
            Some(t0),
            Some(origin),
            origin,
            t0 + Duration::from_millis(600),
        ));

        // 3. 越过 250ms 后，微抖动 3px (< 4px 阈值) -> 仍拒绝
        assert!(!should_accept_mouse_hover_select(
            Some(t0),
            Some(origin),
            (323, 242),
            t0 + Duration::from_millis(600),
        ));

        // 4. 越过 250ms 且光标真实移动 >= 4px -> 允许鼠标接管选中行
        assert!(should_accept_mouse_hover_select(
            Some(t0),
            Some(origin),
            (324, 240),
            t0 + Duration::from_millis(260),
        ));
        assert!(should_accept_mouse_hover_select(
            Some(t0),
            Some(origin),
            (320, 244),
            t0 + Duration::from_millis(300),
        ));

        // 5. 鼠标已接管（守卫清空）后，跨行微动直接放行零粘滞
        assert!(should_accept_mouse_hover_select(
            None,
            None,
            (321, 245),
            t0 + Duration::from_millis(310),
        ));
    }

    #[test]
    fn quick_switch_v2_defaults_and_bounds_config_parse_cleanly() {
        let raw = r#"{
            "schemaVersion": 3,
            "enabled": true,
            "features": { "quickSwitch": true },
            "quickSwitch": {
                "replaceAltTab": false,
                "sameAppEnabled": true,
                "previewInDesktopPosition": true,
                "currentDesktopOnly": true,
                "rememberBounds": true,
                "customWidthDip": 1120,
                "customHeightDip": 680,
                "listWidthRatio": 0.42,
                "customMonitorId": "MON-A",
                "customRelRect": { "x": 0.2, "y": 0.15, "w": 0.5, "h": 0.6 }
            }
        }"#;
        let cfg = WindowKitConfig::from_json_str(raw).expect("parse v3 quickSwitch");
        assert!(!cfg.quick_switch.replace_alt_tab);
        assert!(cfg.quick_switch.same_app_enabled);
        assert!(cfg.quick_switch.preview_in_desktop_position);
        assert!(cfg.quick_switch.current_desktop_only);
        assert!(cfg.quick_switch.remember_bounds);
        assert_eq!(cfg.quick_switch.custom_width_dip, Some(1120.0));
        assert_eq!(cfg.quick_switch.custom_height_dip, Some(680.0));
        assert!((cfg.quick_switch.list_width_ratio - 0.42).abs() < 0.001);
        assert_eq!(cfg.quick_switch.custom_monitor_id, "MON-A");
        assert!(cfg.quick_switch.custom_rel_rect.is_some());
    }

    #[test]
    fn quick_switch_process_identity_rejects_null_hwnd() {
        let id = ProcessIdentity {
            pid: 999_999,
            started_at: 12345,
        };
        assert!(!id.verify_live(HWND::default()));
    }

    #[test]
    fn quick_switch_focus_loss_guard_protects_active_alt_tab_session() {
        // 1. 开窗 280ms 保护期内绝不误关
        assert!(!should_dismiss_on_focus_loss(120, true, false, false, false));

        // 2. 通过 Alt+Tab 打开、未锁定搜索、用户仍物理按住 Alt 且未点鼠标 -> 拒绝瞬态失焦自毁
        assert!(!should_dismiss_on_focus_loss(600, true, false, true, false));

        // 3. 若用户用鼠标点击了外部窗口 -> 立即允许失焦关闭
        assert!(should_dismiss_on_focus_loss(600, true, false, true, true));

        // 4. 若已进入搜索锁定态且未按住 Alt，点击外部失焦 -> 正常关闭
        assert!(should_dismiss_on_focus_loss(600, true, true, false, false));

        // 5. 若 Alt 已松开超过保护期失焦 -> 正常关闭
        assert!(should_dismiss_on_focus_loss(600, true, false, false, false));
    }

    #[test]
    fn quick_switch_mru_sort_is_immune_to_topmost_and_enables_ping_pong() {
        // 模拟场景：EnumWindows 将 TopMost 置顶窗 (999) 排在首位，
        // 但真实前景是 A (101)，上一活动窗是 B (202)，更早之前是 C (303)。
        let mut mru = Vec::new();
        update_mru_stack(&mut mru, 303);
        update_mru_stack(&mut mru, 202);
        update_mru_stack(&mut mru, 101);
        assert_eq!(mru, vec![101, 202, 303]);

        // 1. 首次 Alt+Tab（当前前景 A=101）：TopMost=999 不得挤占 0/1 号位，默认高亮必须是上一窗口 B=202！
        let mut z_order = vec![999_isize, 101, 202, 303, 404];
        sort_entries_by_mru(&mut z_order, &mru, 101, |&h| h);
        assert_eq!(z_order, vec![101, 202, 303, 999, 404]);
        let idx1 = resolve_initial_alt_tab_index(&z_order, 101, false);
        assert_eq!(idx1, 1);
        assert_eq!(z_order[idx1], 202);

        // 2. 切至 B=202 并更新 MRU 后再次轻点 Alt+Tab：默认高亮必须精准切回 A=101（完整 A <-> B 乒乓）！
        update_mru_stack(&mut mru, 202);
        assert_eq!(mru, vec![202, 101, 303]);
        let mut z_order_after = vec![999_isize, 202, 101, 303, 404];
        sort_entries_by_mru(&mut z_order_after, &mru, 202, |&h| h);
        assert_eq!(z_order_after, vec![202, 101, 303, 999, 404]);
        let idx2 = resolve_initial_alt_tab_index(&z_order_after, 202, false);
        assert_eq!(idx2, 1);
        assert_eq!(z_order_after[idx2], 101);

        // 3. 焦点位于桌面/任务栏（fg 不在候选列表中）时，正向 Alt+Tab 直接选中 0 号位最近工作窗
        assert_eq!(resolve_initial_alt_tab_index(&z_order_after, 7777, false), 0);
        // 4. Alt+Shift+Tab 反向默认选中末尾窗口
        assert_eq!(
            resolve_initial_alt_tab_index(&z_order_after, 202, true),
            z_order_after.len() - 1
        );
    }

    #[test]
    fn alt_release_watchdog_and_staging_class_filter_behave_safely() {
        // 1. Windows 10/11 过渡壳层与原生切换器类名必须过滤，真实用户窗口类名正常放行
        assert!(is_transient_shell_staging_class("ForegroundStaging"));
        assert!(is_transient_shell_staging_class("foregroundstaging"));
        assert!(is_transient_shell_staging_class("MultitaskingViewFrame"));
        assert!(is_transient_shell_staging_class("TaskSwitcherWnd"));
        assert!(is_transient_shell_staging_class("TaskSwitcherOverlayWnd"));
        assert!(is_transient_shell_staging_class("XamlExplorerHostIslandWindow"));
        assert!(!is_transient_shell_staging_class("Chrome_WidgetWin_1"));
        assert!(!is_transient_shell_staging_class("CASCADIA_HOSTING_WINDOW_CLASS"));

        // 2. 宽限期内或物理 Alt 仍按下时绝不误触发，且计数器归零
        assert_eq!(should_auto_commit_stale_alt_release(true, false, 40, false, 3), (false, 0));
        assert_eq!(should_auto_commit_stale_alt_release(true, false, 300, true, 3), (false, 0));
        // 3. 搜索锁定态或非 Alt+Tab 呼出绝不自动提交
        assert_eq!(should_auto_commit_stale_alt_release(true, true, 500, false, 3), (false, 0));
        assert_eq!(should_auto_commit_stale_alt_release(false, false, 500, false, 3), (false, 0));

        // 4. 物理 Alt 持续抬起满 QS_ALT_UP_WATCHDOG_TICKS 帧后立即自愈提交
        let mut ticks = 0u8;
        for step in 1..QS_ALT_UP_WATCHDOG_TICKS {
            let (commit, next) = should_auto_commit_stale_alt_release(true, false, 200, false, ticks);
            assert!(!commit, "must not commit early at tick {step}");
            ticks = next;
        }
        let (commit, final_ticks) = should_auto_commit_stale_alt_release(true, false, 200, false, ticks);
        assert!(commit);
        assert_eq!(final_ticks, QS_ALT_UP_WATCHDOG_TICKS);

        // 5. 零抢焦导航态 (search_mode=false) 收到瞬态失焦绝不允许反手抢焦，防止与 ForegroundStaging 死循环拉锯
        assert!(!should_refocus_quick_switch_on_transient_focus_loss(false, true, false));
        assert!(!should_refocus_quick_switch_on_transient_focus_loss(false, false, false));
        assert!(should_refocus_quick_switch_on_transient_focus_loss(true, true, false));
        assert!(!should_refocus_quick_switch_on_transient_focus_loss(true, true, true));
    }

    #[test]
    fn jis_hankaku_zenkaku_guard_protects_japanese_ime_without_blocking_other_layouts() {
        // 1. Japanese IME + JIS 106/109 (0x04110411) or US 101 + Japanese IME (0xE0010411 / 0x04090411)
        //    pressing top-left Hankaku/Zenkaku (scan 0x29) or synthetic scan 0 with VK_OEM_3 (0xC0): must yield to IME
        assert!(is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, 0x0411_0411));
        assert!(is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, 0xE001_0411_u32 as isize));
        assert!(is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, 0x0409_0411));
        assert!(is_jis_hankaku_zenkaku_conflict(0xC0, 0x00, 0x0411_0411));
        // English input with Japanese JIS hardware layout (0x04110409)
        assert!(is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, 0x0411_0409));

        // 2. Native Japanese IME VKs (VK_KANJI=0x19, VK_OEM_AUTO=0xF3, VK_OEM_ENLW=0xF4) always yield
        assert!(is_jis_hankaku_zenkaku_conflict(0x19, 0x29, 0x0411_0411));
        assert!(is_jis_hankaku_zenkaku_conflict(0xF3, 0x29, 0x0411_0411));
        assert!(is_jis_hankaku_zenkaku_conflict(0xF4, 0x29, 0x0411_0411));

        // 3. JIS 106/109 dedicated '@'/'`' key right of 'P' (scan 0x1A) is NOT Hankaku/Zenkaku -> allowed
        assert!(!is_jis_hankaku_zenkaku_conflict(0xC0, 0x1A, 0x0411_0411));

        // 4. Non-Japanese layouts (en-US, zh-CN, de-DE, ru-RU, ar-SA) -> Alt+` works normally
        for hkl in [0x0409_0409_isize, 0x0804_0804, 0x0407_0407, 0x0419_0419, 0x0401_0401] {
            assert!(
                !is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, hkl),
                "non-Japanese HKL 0x{hkl:08X} must not trigger JIS IME guard"
            );
        }
        // Special substituted KLID 0xF011 with en-US input (0x0409) must NOT false-positive
        assert!(!is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, 0xF011_0409_u32 as isize));
    }

    fn make_test_monitor(id: &str, left: i32, top: i32, width: i32, height: i32, is_primary: bool) -> MonitorInfo {
        let physical = RectI::from_xywh(left, top, width, height);
        let work = RectI::from_xywh(left, top, width, height - 40);
        MonitorInfo {
            hmonitor: if is_primary { 1 } else { 2 },
            id: id.to_string(),
            device_name: format!(r"\\.\{id}"),
            friendly_name: id.to_string(),
            physical_rect: physical,
            work_rect: work,
            dpi: 96,
            scale_percent: 100,
            is_primary,
        }
    }

    #[test]
    fn monitor_for_rect_selects_largest_overlap_or_nearest_monitor() {
        let left_sec = make_test_monitor("LEFT_SEC", -1920, 0, 1920, 1080, false);
        let primary = make_test_monitor("PRIMARY", 0, 0, 2560, 1440, true);
        let right_sec = make_test_monitor("RIGHT_SEC", 2560, 0, 1920, 1080, false);
        let monitors = vec![left_sec, primary, right_sec];

        // 1. 位于右侧副屏的窗口
        let on_right = monitor_for_rect(RectI::from_xywh(2700, 100, 900, 600), &monitors).unwrap();
        assert_eq!(on_right.id, "RIGHT_SEC");

        // 2. 位于左侧负坐标副屏的窗口
        let on_left = monitor_for_rect(RectI::from_xywh(-1600, 120, 800, 500), &monitors).unwrap();
        assert_eq!(on_left.id, "LEFT_SEC");

        // 3. 跨主屏与右侧副屏，70% 面积落在右侧副屏 -> 选 RIGHT_SEC
        let span_mostly_right = monitor_for_rect(RectI::from_xywh(2260, 100, 1000, 600), &monitors).unwrap();
        assert_eq!(span_mostly_right.id, "RIGHT_SEC");

        // 4. 略微探出右侧副屏外的离屏窗口 -> 最近显示器回退到 RIGHT_SEC
        let off_right = monitor_for_rect(RectI::from_xywh(4600, 200, 600, 400), &monitors).unwrap();
        assert_eq!(off_right.id, "RIGHT_SEC");

        // 5. 无效矩形 -> 回退主屏 PRIMARY
        let invalid = monitor_for_rect(RectI::new(100, 100, 100, 100), &monitors).unwrap();
        assert_eq!(invalid.id, "PRIMARY");
    }

    #[test]
    fn quick_switch_dual_monitor_minimized_window_maps_to_secondary_without_panic() {
        // 复现 #430：主屏 2560x1440，右侧副屏 [2560..4480, 0..1080]
        // 最小化窗口的 GetWindowRect 为 (-32000, -32000)，GetWindowPlacement 还原矩形位于副屏 left=2600
        let primary = make_test_monitor("PRIMARY", 0, 0, 2560, 1440, true);
        let right_sec = make_test_monitor("RIGHT_SEC", 2560, 0, 1920, 1080, false);
        let monitors = vec![primary.clone(), right_sec];

        let minimized_sentinel = RectI::from_xywh(-32000, -32000, 160, 28);
        let normal_on_right = RectI::from_xywh(2600, 104, 960, 520);

        let norm = resolve_quick_switch_preview_norm_rect(
            minimized_sentinel,
            Some(normal_on_right),
            true,
            &monitors,
            Some(&primary),
        )
        .expect("must resolve normalized preview rect on secondary monitor");

        let (nx, ny, nw, nh) = norm;
        // 必须归属右侧副屏 (work_rect = [2560, 0, 4480, 1040])，而非错误落回主屏导致 nx 溢出！
        assert!((nx - (40.0 / 1920.0)).abs() < 1e-3, "expected secondary x, got {nx}");
        assert!((ny - 0.10).abs() < 1e-3, "expected secondary y, got {ny}");
        assert!((nw - 0.50).abs() < 1e-3, "expected secondary w, got {nw}");
        assert!((nh - 0.50).abs() < 1e-3, "expected secondary h, got {nh}");
        assert!(nx + nw <= 1.0 + 1e-6 && ny + nh <= 1.0 + 1e-6);
    }

    #[test]
    fn quick_switch_preview_norm_handles_negative_left_monitor_and_overflow_edges() {
        let primary = make_test_monitor("PRIMARY", 0, 0, 2560, 1440, true);
        let left_sec = make_test_monitor("LEFT_SEC", -1920, 0, 1920, 1080, false);
        let monitors = vec![primary.clone(), left_sec];

        // 1. 左侧负坐标副屏上的最小化窗口
        let left_normal = RectI::from_xywh(-1440, 260, 960, 520);
        let (nx, ny, nw, nh) = resolve_quick_switch_preview_norm_rect(
            RectI::from_xywh(-32000, -32000, 160, 28),
            Some(left_normal),
            true,
            &monitors,
            Some(&primary),
        )
        .expect("left negative monitor rect");
        assert!((nx - 0.25).abs() < 1e-3);
        assert!((ny - 0.25).abs() < 1e-3);
        assert!((nw - 0.50).abs() < 1e-3);
        assert!((nh - 0.50).abs() < 1e-3);

        // 2. 极端场景：单屏列表但窗口坐标位于屏幕右侧极远溢出处（例如拔屏瞬间残影）+ 零宽高
        let single_mon = vec![primary.clone()];
        let far_right = RectI::from_xywh(5200, 2800, 0, 0);
        let (nx, ny, nw, nh) = resolve_quick_switch_preview_norm_rect(
            far_right,
            None,
            false,
            &single_mon,
            Some(&primary),
        )
        .expect("far right overflow must not panic");
        assert!(nx >= 0.0 && nx <= 0.90 + 1e-6);
        assert!(ny >= 0.0 && ny <= 0.90 + 1e-6);
        assert!(nw >= 0.10 - 1e-6 && nx + nw <= 1.0 + 1e-6);
        assert!(nh >= 0.10 - 1e-6 && ny + nh <= 1.0 + 1e-6);

        // 3. 最小化窗且 GetWindowPlacement 失败返回 None（保留哨兵坐标）-> 优雅回退不 panic
        let (nx, ny, nw, nh) = resolve_quick_switch_preview_norm_rect(
            RectI::from_xywh(-32000, -32000, 160, 28),
            None,
            true,
            &monitors,
            Some(&primary),
        )
        .expect("minimized without placement must fallback cleanly");
        assert!(nx >= 0.0 && ny >= 0.0 && nw >= 0.10 - 1e-6 && nh >= 0.10 - 1e-6);
        assert!(nx + nw <= 1.0 + 1e-6 && ny + nh <= 1.0 + 1e-6);
    }
}
