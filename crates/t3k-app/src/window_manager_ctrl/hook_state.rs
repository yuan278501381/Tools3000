//! P1 窗口管理键鼠仲裁纯状态机 (`window_manager_ctrl/hook_state.rs`)。
//!
//! 1:1 迁入原 `v1.7.25` (`src/window_kit/src/main.rs` + `hook_policy.rs`) 全部经过千名用户实战打磨的
//! 物理修饰键、AltGr、原生 Alt+Tab 互斥、JIS 日语 IME 避让、Alt 菜单栏抑制与零阻塞轻工具判定规则，
//! 并针对 P1 <-> P3 跨进程架构升级：
//! - 统一使用与 P3 `t3k-window-manager` 100% 对齐的 `QS_MOD_ALT(1) / QS_MOD_CTRL(2) / QS_MOD_SHIFT(4)`；
//! - 覆盖 `WS_EX_NOACTIVATE` 零抢焦态下全 26 字母拼音直输、`1-9` 直达、`Delete`/`F4-F9`/`Ctrl+P/Z/T/W`；
//! - `Alt+拖拽` 240Hz (`4ms`) 采样 + 末帧防丢坐标 flush + 光标下真实窗口进程排除 + 自有交互浮层避让；
//! - 透明度滚轮彻底零 `SendMessageTimeoutW`（Rule-R1），纯本地几何判定标题栏带 + `#393` 贴图 Alt+滚轮放行。

use t3k_hooks::constants::{
    TAG_INTERNAL_WINDOWKIT_FG, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F4, VK_F9,
    VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_OEM_2, VK_OEM_3, VK_RCONTROL,
    VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};

/// P1 -> P3 `inputQsKey.modMask` 单一事实源位图（与 `t3k-window-manager::core::constants::QS_MOD_*` 1:1 对齐）。
pub const QS_MOD_ALT: u32 = 1 << 0;
pub const QS_MOD_CTRL: u32 = 1 << 1;
pub const QS_MOD_SHIFT: u32 = 1 << 2;

/// Win32 `KBDLLHOOKSTRUCT.flags` 常用标志位。
pub const LLKHF_EXTENDED_BIT: u32 = 0x01;
pub const LLKHF_INJECTED_BIT: u32 = 0x10;
pub const LLKHF_ALTDOWN_BIT: u32 = 0x20;

/// 物理修饰键追踪位图（含 AltGr 伴生伪 `LCtrl` 标记位）。
pub const PHYS_MOD_LALT: u32 = 1 << 0;
pub const PHYS_MOD_RALT: u32 = 1 << 1;
pub const PHYS_MOD_LCTRL: u32 = 1 << 2;
pub const PHYS_MOD_RCTRL: u32 = 1 << 3;
pub const PHYS_MOD_LSHIFT: u32 = 1 << 4;
pub const PHYS_MOD_RSHIFT: u32 = 1 << 5;
pub const PHYS_MOD_LWIN: u32 = 1 << 6;
pub const PHYS_MOD_RWIN: u32 = 1 << 7;
pub const PHYS_MOD_ALTGR_LCTRL: u32 = 1 << 8;

/// AltGr 伴生伪 LCtrl 扫描码与配对时间窗（毫秒）。
pub const ALTGR_FAKE_LCTRL_SCAN: u32 = 0x21D;
pub const ALTGR_PAIR_WINDOW_MS: u32 = 15;
/// 物理修饰键常规陈旧自愈时间窗（毫秒）。
pub const PHYS_MOD_STALE_HEAL_MS: u32 = 60;
/// 活跃 Alt+Tab 切窗会话期间的 Alt 陈旧自愈时间窗（毫秒）。
pub const PHYS_ALT_ACTIVE_SESSION_HEAL_MS: u32 = 250;
/// 系统原生 Alt+Tab 互斥态超时自愈时间窗（毫秒）。
pub const NATIVE_ALT_TAB_STALE_HEAL_MS: u32 = 120;

/// Alt+拖拽 240Hz 高刷跟手采样间隔（毫秒）。
pub const ALT_DRAG_MOVE_THROTTLE_MS: u32 = 4;

/// 同应用速切修饰键位图（内部语义清晰常量）。
pub const SAME_APP_MOD_ALT: u32 = 1 << 0;
pub const SAME_APP_MOD_CTRL: u32 = 1 << 1;
pub const SAME_APP_MOD_SHIFT: u32 = 1 << 2;
pub const SAME_APP_MOD_WIN: u32 = 1 << 3;

const WIN32_PRIMARY_LANG_JAPANESE: u16 = 0x11;
const SCAN_CODE_OEM3_GRAVE_OR_HANKAKU: u32 = 0x29;
const VK_KANJI_CODE: u32 = 0x19;
const VK_OEM_AUTO_CODE: u32 = 0xF3;
const VK_OEM_ENLW_CODE: u32 = 0xF4;

/// 融合后的 4 路有效修饰键态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EffectiveMods {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub win: bool,
}

impl EffectiveMods {
    /// 编码为 P3 QuickSwitch 期望的 `QS_MOD_*` 位图（`Alt=1, Ctrl=2, Shift=4`）。
    #[inline]
    pub const fn to_qs_mod_mask(self) -> u32 {
        (if self.alt { QS_MOD_ALT } else { 0 })
            | (if self.ctrl { QS_MOD_CTRL } else { 0 })
            | (if self.shift { QS_MOD_SHIFT } else { 0 })
    }
}

/// 系统原生 Alt+Tab 互斥状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NativeAltTabSessionState {
    pub active: bool,
    pub last_active_time_ms: u32,
}

/// QuickSwitch 键盘钩子单步裁决结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookQsDecision {
    PassThrough,
    SwallowOnly,
    AltTabStep { reverse: bool, same_app: bool },
    QuickSwitchKey { vk: u16, mod_mask: u32 },
}

/// 综合原生切窗互斥后的完整分发结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HookDispatchOutcome {
    pub decision: HookQsDecision,
    pub native_session: NativeAltTabSessionState,
    pub yielded_to_native_switcher: bool,
}

/// 物理修饰键实时追踪器（驻留在 `WindowManagerLiveState` 互斥轻量结构内，无堆分配）。
#[derive(Debug, Clone, Copy, Default)]
pub struct PhysModTracker {
    pub phys_mods: u32,
    pub last_lctrl_time: u32,
    pub last_lctrl_scan: u32,
    pub last_lalt_ms: u32,
    pub last_ralt_ms: u32,
    pub last_rctrl_ms: u32,
    pub last_shift_ms: u32,
    pub last_win_ms: u32,
    pub qs_alt_session_start_ms: u32,
    pub native_session: NativeAltTabSessionState,
    pub alt_menu_mask_sent: bool,
    pub mouse_alt_combo_pending: bool,
}

/// 实时异步修饰键快照（单次调用读取 6 路硬件键位）。
#[derive(Debug, Clone, Copy, Default)]
pub struct AsyncModSnapshot {
    pub lalt: bool,
    pub ralt: bool,
    pub alt: bool,
    pub lctrl: bool,
    pub rctrl: bool,
    pub shift: bool,
    pub win: bool,
}

impl PhysModTracker {
    /// 推进单条物理/注入键盘事件的修饰键位图与时间戳。
    #[inline]
    pub fn record_key_event(
        &mut self,
        vk: u32,
        scan_code: u32,
        ll_flags: u32,
        now_ms: u32,
        is_down: bool,
        is_up: bool,
    ) -> u32 {
        let prev = self.phys_mods;
        let (next, lctrl_t, lctrl_s) = update_phys_mods_state(
            self.phys_mods,
            self.last_lctrl_time,
            self.last_lctrl_scan,
            vk,
            scan_code,
            ll_flags,
            now_ms,
            is_down,
            is_up,
        );
        self.phys_mods = next;
        self.last_lctrl_time = lctrl_t;
        self.last_lctrl_scan = lctrl_s;

        if is_down && (ll_flags & LLKHF_INJECTED_BIT) == 0 {
            let ext = (ll_flags & LLKHF_EXTENDED_BIT) != 0;
            match vk {
                VK_LMENU => self.last_lalt_ms = now_ms,
                VK_RMENU => self.last_ralt_ms = now_ms,
                VK_MENU => {
                    if ext {
                        self.last_ralt_ms = now_ms;
                    } else {
                        self.last_lalt_ms = now_ms;
                    }
                }
                VK_RCONTROL => self.last_rctrl_ms = now_ms,
                VK_CONTROL if ext => self.last_rctrl_ms = now_ms,
                VK_LSHIFT | VK_RSHIFT | VK_SHIFT => self.last_shift_ms = now_ms,
                VK_LWIN | VK_RWIN => self.last_win_ms = now_ms,
                _ => {}
            }
        }
        prev
    }

    /// 执行陈旧物理修饰键自愈，返回是否需要强制收尾陈旧 Alt+Tab 会话。
    #[inline]
    pub fn heal_and_check_stale_session(
        &mut self,
        now_ms: u32,
        async_mods: AsyncModSnapshot,
        qs_alt_session_active: bool,
    ) -> bool {
        let before = self.phys_mods;
        let after = heal_stale_phys_mods(
            before,
            now_ms,
            self.last_lalt_ms,
            self.last_ralt_ms,
            self.last_lctrl_time,
            self.last_rctrl_ms,
            self.last_win_ms,
            self.last_shift_ms,
            async_mods.lalt,
            async_mods.ralt,
            async_mods.lctrl,
            async_mods.rctrl,
            async_mods.shift,
            async_mods.win,
            qs_alt_session_active,
        );
        self.phys_mods = after;
        should_force_end_stale_qs_alt_session(
            qs_alt_session_active,
            before,
            after,
            async_mods.lalt,
            async_mods.ralt,
            now_ms,
            self.last_lalt_ms,
            self.last_ralt_ms,
            self.qs_alt_session_start_ms,
        )
    }

    /// Overlay 退出或暂停时清理瞬态会话锁。
    pub fn reset_transient(&mut self) {
        self.qs_alt_session_start_ms = 0;
        self.native_session = NativeAltTabSessionState::default();
        self.alt_menu_mask_sent = false;
        self.mouse_alt_combo_pending = false;
    }
}

#[inline]
pub const fn is_own_synthetic_unlock_event(is_injected: bool, extra_info: usize) -> bool {
    is_injected && extra_info == TAG_INTERNAL_WINDOWKIT_FG
}

/// 判定窗口类名是否属于 Windows 系统原生任务切换器或前台舞台窗口。
pub fn is_windows_native_task_switcher_class(class_name: &str, process_name: Option<&str>) -> bool {
    let cls = class_name.trim();
    if cls.is_empty() {
        return false;
    }
    if matches!(
        cls,
        "MultitaskingViewFrame"
            | "TaskSwitcherWnd"
            | "TaskSwitcherOverlayWnd"
            | "ForegroundStaging"
    ) || cls.eq_ignore_ascii_case("MultitaskingViewFrame")
        || cls.eq_ignore_ascii_case("TaskSwitcherWnd")
        || cls.eq_ignore_ascii_case("TaskSwitcherOverlayWnd")
        || cls.eq_ignore_ascii_case("ForegroundStaging")
    {
        return true;
    }
    if cls.eq_ignore_ascii_case("XamlExplorerHostIslandWindow") {
        return match process_name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(proc_name) => {
                let base = proc_name.rsplit(['\\', '/']).next().unwrap_or(proc_name);
                base.eq_ignore_ascii_case("explorer.exe")
            }
            None => true,
        };
    }
    false
}

/// 判定窗口类名是否属于 Tools3000 自有交互浮层（Alt+拖拽 与 透明度滚轮 必须避让，
/// 保护 `#393` 贴图 Alt+滚轮 1% 精细缩放与截图/标注/放大镜/切窗等交互）。
pub fn is_tools3000_interactive_overlay_class(class_name: &str) -> bool {
    let cls = class_name.trim();
    matches!(
        cls,
        "Tools3000_CaptureOverlay"
            | "Tools3000_ScrollCaptureOverlay"
            | "Tools3000_PinWindow"
            | "Tools3000_PinZoomStage"
            | "Tools3000_PinFloatingBarWindow"
            | "Tools3000_PinNotePopup"
            | "Tools3000_SpotlightOverlay"
            | "Tools3000_ScreenAnnotatorOverlay"
            | "Tools3000_CollageEditor"
            | "Tools3000_WindowKit_QuickSwitch"
            | "Tools3000_WindowKit_SnapZones"
            | "Tools3000_WindowKit_LayoutEditor"
            | "Tools3000_WindowKit_CaptureFrame"
            | "Tools3000_WindowKit_WorkspaceHub"
    )
}

/// 判定窗口类名是否属于系统桌面/任务栏（禁止 Alt+拖拽与标题栏滚轮调透）。
pub fn is_system_shell_desktop_class(class_name: &str) -> bool {
    let cls = class_name.trim();
    cls.eq_ignore_ascii_case("Progman")
        || cls.eq_ignore_ascii_case("WorkerW")
        || cls.eq_ignore_ascii_case("Shell_TrayWnd")
        || cls.eq_ignore_ascii_case("Shell_SecondaryTrayWnd")
        || cls.eq_ignore_ascii_case("NotifyIconOverflowWindow")
}

/// 检测日语 JIS / Japanese IME 下的 `Alt + 半角/全角` 冲突键，安全避让系统 IME。
#[inline]
pub const fn is_japanese_ime_hankaku_conflict(vk: u32, scan_code: u32, hkl_raw: usize) -> bool {
    if vk == VK_KANJI_CODE || vk == VK_OEM_AUTO_CODE || vk == VK_OEM_ENLW_CODE {
        return true;
    }
    if vk != VK_OEM_3 {
        return false;
    }
    let input_primary = (hkl_raw as u16) & 0x03FF;
    let layout_primary = ((hkl_raw >> 16) as u16) & 0x03FF;
    let is_ja = input_primary == WIN32_PRIMARY_LANG_JAPANESE
        || layout_primary == WIN32_PRIMARY_LANG_JAPANESE;
    is_ja && (scan_code == SCAN_CODE_OEM3_GRAVE_OR_HANKAKU || scan_code == 0)
}

#[inline]
pub fn should_send_alt_menu_suppress_mask(
    was_active: bool,
    phys_alt_held: bool,
    fg_class: &str,
) -> bool {
    !was_active && phys_alt_held && !is_windows_native_task_switcher_class(fg_class, None)
}

#[inline]
pub const fn should_send_alt_up_fallback_mask(
    already_masked: bool,
    mouse_alt_combo_pending: bool,
    trigger_alt_release: bool,
) -> bool {
    !already_masked && (mouse_alt_combo_pending || trigger_alt_release)
}

/// 纯函数：依据硬件键盘事件更新 9 位物理修饰键状态（含 AltGr 伴生伪 LCtrl 自动隔离）。
#[inline]
#[allow(clippy::too_many_arguments)]
pub const fn update_phys_mods_state(
    mut mods: u32,
    mut last_lctrl_time: u32,
    mut last_lctrl_scan: u32,
    vk: u32,
    scan_code: u32,
    flags: u32,
    time: u32,
    is_down: bool,
    is_up: bool,
) -> (u32, u32, u32) {
    if (flags & LLKHF_INJECTED_BIT) != 0 {
        return (mods, last_lctrl_time, last_lctrl_scan);
    }
    let extended = (flags & LLKHF_EXTENDED_BIT) != 0;

    if is_down {
        match vk {
            VK_LMENU => mods |= PHYS_MOD_LALT,
            VK_RMENU => {
                mods |= PHYS_MOD_RALT;
                if (mods & PHYS_MOD_LCTRL) != 0
                    && (last_lctrl_scan == ALTGR_FAKE_LCTRL_SCAN
                        || time.wrapping_sub(last_lctrl_time) <= ALTGR_PAIR_WINDOW_MS)
                {
                    mods |= PHYS_MOD_ALTGR_LCTRL;
                }
            }
            VK_MENU => {
                if extended {
                    mods |= PHYS_MOD_RALT;
                } else {
                    mods |= PHYS_MOD_LALT;
                }
            }
            VK_LCONTROL => {
                mods |= PHYS_MOD_LCTRL;
                last_lctrl_time = time;
                last_lctrl_scan = scan_code;
                if scan_code == ALTGR_FAKE_LCTRL_SCAN {
                    mods |= PHYS_MOD_ALTGR_LCTRL;
                } else {
                    mods &= !PHYS_MOD_ALTGR_LCTRL;
                }
            }
            VK_RCONTROL => mods |= PHYS_MOD_RCTRL,
            VK_CONTROL => {
                if extended {
                    mods |= PHYS_MOD_RCTRL;
                } else {
                    mods |= PHYS_MOD_LCTRL;
                }
            }
            VK_LSHIFT => mods |= PHYS_MOD_LSHIFT,
            VK_RSHIFT => mods |= PHYS_MOD_RSHIFT,
            VK_SHIFT => mods |= PHYS_MOD_LSHIFT,
            VK_LWIN => mods |= PHYS_MOD_LWIN,
            VK_RWIN => mods |= PHYS_MOD_RWIN,
            _ => {}
        }
    } else if is_up {
        match vk {
            VK_LMENU => mods &= !PHYS_MOD_LALT,
            VK_RMENU => {
                mods &= !PHYS_MOD_RALT;
                if (mods & PHYS_MOD_ALTGR_LCTRL) != 0 {
                    mods &= !(PHYS_MOD_ALTGR_LCTRL | PHYS_MOD_LCTRL);
                }
            }
            VK_MENU => mods &= !(PHYS_MOD_LALT | PHYS_MOD_RALT),
            VK_LCONTROL => mods &= !(PHYS_MOD_LCTRL | PHYS_MOD_ALTGR_LCTRL),
            VK_RCONTROL => mods &= !PHYS_MOD_RCTRL,
            VK_CONTROL => mods &= !(PHYS_MOD_LCTRL | PHYS_MOD_RCTRL | PHYS_MOD_ALTGR_LCTRL),
            VK_LSHIFT => mods &= !PHYS_MOD_LSHIFT,
            VK_RSHIFT => mods &= !PHYS_MOD_RSHIFT,
            VK_SHIFT => mods &= !(PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT),
            VK_LWIN => mods &= !PHYS_MOD_LWIN,
            VK_RWIN => mods &= !PHYS_MOD_RWIN,
            _ => {}
        }
    }

    (mods, last_lctrl_time, last_lctrl_scan)
}

/// 纯函数：60ms / 250ms 陈旧物理修饰键位自愈（防止提权窗/锁屏丢失 KEYUP 导致永久卡键）。
#[inline]
#[allow(clippy::too_many_arguments)]
pub const fn heal_stale_phys_mods(
    mut mods: u32,
    now_ms: u32,
    last_lalt_ms: u32,
    last_ralt_ms: u32,
    last_lctrl_ms: u32,
    last_rctrl_ms: u32,
    last_win_ms: u32,
    last_shift_ms: u32,
    async_lalt: bool,
    async_ralt: bool,
    async_lctrl: bool,
    async_rctrl: bool,
    async_shift: bool,
    async_win: bool,
    qs_alt_session_active: bool,
) -> u32 {
    if !qs_alt_session_active {
        if (mods & PHYS_MOD_LALT) != 0
            && !async_lalt
            && now_ms.wrapping_sub(last_lalt_ms) > PHYS_MOD_STALE_HEAL_MS
        {
            mods &= !PHYS_MOD_LALT;
        }
        if (mods & PHYS_MOD_RALT) != 0
            && !async_ralt
            && now_ms.wrapping_sub(last_ralt_ms) > PHYS_MOD_STALE_HEAL_MS
        {
            mods &= !(PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL);
        }
    } else if (mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0 && !async_lalt && !async_ralt {
        let lalt_stale = (mods & PHYS_MOD_LALT) == 0
            || now_ms.wrapping_sub(last_lalt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        let ralt_stale = (mods & PHYS_MOD_RALT) == 0
            || now_ms.wrapping_sub(last_ralt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        if lalt_stale && ralt_stale {
            mods &= !(PHYS_MOD_LALT | PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL);
        }
    }
    if (mods & PHYS_MOD_LCTRL) != 0
        && !async_lctrl
        && now_ms.wrapping_sub(last_lctrl_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !(PHYS_MOD_LCTRL | PHYS_MOD_ALTGR_LCTRL);
    }
    if (mods & PHYS_MOD_RCTRL) != 0
        && !async_rctrl
        && now_ms.wrapping_sub(last_rctrl_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !PHYS_MOD_RCTRL;
    }
    if (mods & (PHYS_MOD_LWIN | PHYS_MOD_RWIN)) != 0
        && !async_win
        && now_ms.wrapping_sub(last_win_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !(PHYS_MOD_LWIN | PHYS_MOD_RWIN);
    }
    if (mods & (PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT)) != 0
        && !async_shift
        && now_ms.wrapping_sub(last_shift_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !(PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT);
    }
    mods
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub const fn should_force_end_stale_qs_alt_session(
    qs_alt_session_active: bool,
    phys_mods_before_heal: u32,
    phys_mods_after_heal: u32,
    async_lalt: bool,
    async_ralt: bool,
    now_ms: u32,
    last_lalt_ms: u32,
    last_ralt_ms: u32,
    session_start_ms: u32,
) -> bool {
    if !qs_alt_session_active || async_lalt || async_ralt {
        return false;
    }
    let alt_mask = PHYS_MOD_LALT | PHYS_MOD_RALT;
    if (phys_mods_before_heal & alt_mask) != 0 && (phys_mods_after_heal & alt_mask) == 0 {
        return true;
    }
    if (phys_mods_after_heal & alt_mask) == 0 {
        let lalt_expired = last_lalt_ms == 0
            || now_ms.wrapping_sub(last_lalt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        let ralt_expired = last_ralt_ms == 0
            || now_ms.wrapping_sub(last_ralt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        let session_expired = session_start_ms == 0
            || now_ms.wrapping_sub(session_start_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        return lalt_expired && ralt_expired && session_expired;
    }
    false
}

/// 融合硬件物理位图、`LLKHF_ALTDOWN` 与实时异步键态，彻底剔除 AltGr 伪 LCtrl 误判。
#[inline]
pub const fn resolve_effective_mods(
    phys_mods: u32,
    ll_flags: u32,
    async_mods: AsyncModSnapshot,
) -> EffectiveMods {
    let altgr_fake_lctrl =
        (phys_mods & PHYS_MOD_RALT) != 0 && (phys_mods & PHYS_MOD_ALTGR_LCTRL) != 0;
    let alt = (ll_flags & LLKHF_ALTDOWN_BIT) != 0
        || (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0
        || async_mods.alt
        || async_mods.lalt
        || async_mods.ralt;
    let real_lctrl = (phys_mods & PHYS_MOD_LCTRL) != 0 && !altgr_fake_lctrl;
    let real_rctrl = (phys_mods & PHYS_MOD_RCTRL) != 0;
    let async_real_ctrl = if altgr_fake_lctrl {
        async_mods.rctrl
    } else {
        async_mods.lctrl || async_mods.rctrl
    };
    let ctrl = real_lctrl || real_rctrl || async_real_ctrl;
    let shift = (phys_mods & (PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT)) != 0 || async_mods.shift;
    let win = (phys_mods & (PHYS_MOD_LWIN | PHYS_MOD_RWIN)) != 0 || async_mods.win;
    EffectiveMods {
        alt,
        ctrl,
        shift,
        win,
    }
}

#[inline]
pub const fn matches_same_app_hotkey(
    vk: u32,
    mods: EffectiveMods,
    target_vk: u32,
    target_mods: u32,
) -> Option<bool> {
    if target_vk == 0 || vk != target_vk {
        return None;
    }
    let req_alt = (target_mods & SAME_APP_MOD_ALT) != 0;
    let req_ctrl = (target_mods & SAME_APP_MOD_CTRL) != 0;
    let req_shift = (target_mods & SAME_APP_MOD_SHIFT) != 0;
    let req_win = (target_mods & SAME_APP_MOD_WIN) != 0;
    if mods.alt != req_alt || mods.ctrl != req_ctrl || mods.win != req_win {
        return None;
    }
    if req_shift {
        if mods.shift { Some(false) } else { None }
    } else {
        Some(mods.shift)
    }
}

/// 纯函数：判定 QuickSwitch 全量键盘裁决矩阵（100% 覆盖零抢焦直输与搜索锁放行）。
#[inline]
#[allow(clippy::too_many_arguments)]
pub const fn decide_quick_switch_hook_action_with_hotkey(
    vk: u32,
    is_down: bool,
    is_up: bool,
    mods: EffectiveMods,
    qs_enabled: bool,
    same_app_enabled: bool,
    same_app_vk: u32,
    same_app_mods: u32,
    jis_ime_grave_conflict: bool,
    qs_open: bool,
    qs_alt_session_active: bool,
    qs_search_locked: bool,
    has_query: bool,
) -> HookQsDecision {
    let active_qs = qs_open || qs_alt_session_active;

    // 1. 面板已开或切窗会话进行中：拦截 Tab UP 防泄露；Tab DOWN 继续步进
    if active_qs && vk == VK_TAB && !mods.win && !mods.ctrl {
        if is_up {
            return HookQsDecision::SwallowOnly;
        }
        if is_down {
            if mods.alt {
                return HookQsDecision::AltTabStep {
                    reverse: mods.shift,
                    same_app: false,
                };
            }
            if !qs_search_locked {
                let mod_mask = if mods.shift { QS_MOD_SHIFT } else { 0 };
                return HookQsDecision::QuickSwitchKey {
                    vk: vk as u16,
                    mod_mask,
                };
            }
        }
    }

    if !is_down {
        return HookQsDecision::PassThrough;
    }

    // 2. 全局 Alt+Tab / Alt+Shift+Tab 接管
    if qs_enabled && vk == VK_TAB && mods.alt && !mods.ctrl && !mods.win {
        return HookQsDecision::AltTabStep {
            reverse: mods.shift,
            same_app: false,
        };
    }

    // 3. 同应用速切（避让日语 JIS Alt+半角/全角）
    if same_app_enabled && same_app_vk != 0 {
        let block_jis = jis_ime_grave_conflict
            && same_app_vk == VK_OEM_3
            && same_app_mods == SAME_APP_MOD_ALT;
        if !block_jis
            && let Some(reverse) = matches_same_app_hotkey(vk, mods, same_app_vk, same_app_mods)
        {
            return HookQsDecision::AltTabStep {
                reverse,
                same_app: true,
            };
        }
    }

    // 4. QuickSwitch 面板可见时的快捷控制与零抢焦输入转发
    if qs_open && !mods.win {
        let mod_mask = mods.to_qs_mod_mask();
        let is_digit = matches!(vk, 0x31..=0x39 | 0x61..=0x69);

        // 搜索框已锁焦（面板持有真正键盘焦点与 IMM32 中文输入法）：
        // 仅拦截带 Alt/Ctrl 修饰的 1..9 直达，其余字符/退格/方向键全部放行给面板自身输入框。
        if qs_search_locked {
            if is_digit && (mods.alt || mods.ctrl) {
                return HookQsDecision::QuickSwitchKey {
                    vk: vk as u16,
                    mod_mask,
                };
            }
            return HookQsDecision::PassThrough;
        }

        // 零抢焦态（WS_EX_NOACTIVATE）：绝不让导航/搜索/窗口操作键泄露给前景第三方应用！
        let intercept_digit = is_digit && (mods.alt || mods.ctrl || !has_query);
        let is_nav_or_edit = matches!(
            vk,
            VK_UP | VK_DOWN | VK_RETURN | VK_ESCAPE | VK_BACK | VK_SPACE | VK_OEM_2 | VK_DELETE
        );
        let is_fn_action = vk >= VK_F4 && vk <= VK_F9;
        let is_alpha = matches!(vk, 0x41..=0x5A);
        // Ctrl+P(置顶) / Ctrl+Z(下一分屏) / Ctrl+T(托盘) / Ctrl+W(关闭)
        let is_ctrl_window_cmd = mods.ctrl
            && !mods.alt
            && matches!(vk, 0x50 | 0x5A | 0x54 | 0x57);

        if intercept_digit
            || (!mods.ctrl && (is_nav_or_edit || is_fn_action || is_alpha))
            || is_ctrl_window_cmd
        {
            return HookQsDecision::QuickSwitchKey {
                vk: vk as u16,
                mod_mask,
            };
        }
    }

    HookQsDecision::PassThrough
}

#[inline]
const fn is_alt_tab_trigger_down(vk: u32, is_down: bool, mods: EffectiveMods) -> bool {
    is_down && vk == VK_TAB && mods.alt && !mods.ctrl && !mods.win
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub const fn reconcile_native_alt_tab_session_before_dispatch(
    mut state: NativeAltTabSessionState,
    vk: u32,
    is_down: bool,
    is_injected: bool,
    prev_phys_mods: u32,
    phys_mods: u32,
    ll_flags: u32,
    async_mods: AsyncModSnapshot,
    now_ms: u32,
) -> NativeAltTabSessionState {
    if !state.active {
        return state;
    }
    let is_alt_vk = vk == VK_LMENU || vk == VK_RMENU || vk == VK_MENU;
    if !is_injected
        && is_down
        && is_alt_vk
        && (prev_phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0
    {
        state.active = false;
        state.last_active_time_ms = 0;
        return state;
    }
    let any_alt_down = (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0
        || async_mods.lalt
        || async_mods.ralt
        || async_mods.alt
        || (ll_flags & LLKHF_ALTDOWN_BIT) != 0;
    if !any_alt_down
        && now_ms.wrapping_sub(state.last_active_time_ms) > NATIVE_ALT_TAB_STALE_HEAL_MS
    {
        state.active = false;
        state.last_active_time_ms = 0;
    }
    state
}

#[inline]
pub const fn should_reset_native_alt_tab_session_on_alt_up(
    vk: u32,
    is_up: bool,
    is_injected: bool,
    extra_info: usize,
    phys_mods: u32,
    async_lalt: bool,
    async_ralt: bool,
) -> bool {
    if !is_up || !(vk == VK_LMENU || vk == VK_RMENU || vk == VK_MENU) {
        return false;
    }
    if is_own_synthetic_unlock_event(is_injected, extra_info) {
        return false;
    }
    if is_injected {
        return (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0 && !async_lalt && !async_ralt;
    }
    (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub const fn should_trigger_alt_release_commit(
    vk: u32,
    is_up: bool,
    is_injected: bool,
    extra_info: usize,
    mut phys_mods: u32,
    async_lalt: bool,
    async_ralt: bool,
    qs_open: bool,
    qs_alt_session: bool,
) -> (bool, u32) {
    if !is_up || !(vk == VK_LMENU || vk == VK_RMENU || vk == VK_MENU) {
        return (false, phys_mods);
    }
    if is_own_synthetic_unlock_event(is_injected, extra_info) {
        return (false, phys_mods);
    }
    if is_injected {
        let active = qs_open || qs_alt_session;
        if active && (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0 && !async_lalt && !async_ralt
        {
            return (true, phys_mods);
        }
        return (false, phys_mods);
    }
    if (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0 && !async_lalt && !async_ralt {
        phys_mods &= !(PHYS_MOD_LALT | PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL);
    }
    let should_commit =
        (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0 && (qs_open || qs_alt_session);
    (should_commit, phys_mods)
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn evaluate_quick_switch_hook_step(
    vk: u32,
    is_down: bool,
    is_up: bool,
    mods: EffectiveMods,
    muted_now: bool,
    qs_enabled: bool,
    same_app_enabled: bool,
    same_app_vk: u32,
    same_app_mods: u32,
    jis_ime_grave_conflict: bool,
    qs_open: bool,
    qs_alt_session_active: bool,
    qs_search_locked: bool,
    has_query: bool,
    mut native_session: NativeAltTabSessionState,
    now_ms: u32,
    check_fg_native_switcher: impl FnOnce() -> bool,
) -> HookDispatchOutcome {
    let active_qs = qs_open || qs_alt_session_active;

    if muted_now {
        if !active_qs && is_alt_tab_trigger_down(vk, is_down, mods) {
            native_session.active = true;
            native_session.last_active_time_ms = now_ms;
            return HookDispatchOutcome {
                decision: HookQsDecision::PassThrough,
                native_session,
                yielded_to_native_switcher: true,
            };
        }
        return HookDispatchOutcome {
            decision: HookQsDecision::PassThrough,
            native_session,
            yielded_to_native_switcher: false,
        };
    }

    if native_session.active && !active_qs {
        let is_switcher_key = vk == VK_TAB || (same_app_vk != 0 && vk == same_app_vk);
        if is_down && is_switcher_key {
            native_session.last_active_time_ms = now_ms;
        }
        return HookDispatchOutcome {
            decision: HookQsDecision::PassThrough,
            native_session,
            yielded_to_native_switcher: is_switcher_key,
        };
    }

    let decision = decide_quick_switch_hook_action_with_hotkey(
        vk,
        is_down,
        is_up,
        mods,
        qs_enabled,
        same_app_enabled,
        same_app_vk,
        same_app_mods,
        jis_ime_grave_conflict,
        qs_open,
        qs_alt_session_active,
        qs_search_locked,
        has_query,
    );

    if !active_qs {
        match decision {
            HookQsDecision::AltTabStep { .. } => {
                if check_fg_native_switcher() {
                    native_session.active = true;
                    native_session.last_active_time_ms = now_ms;
                    return HookDispatchOutcome {
                        decision: HookQsDecision::PassThrough,
                        native_session,
                        yielded_to_native_switcher: true,
                    };
                }
            }
            HookQsDecision::PassThrough if is_alt_tab_trigger_down(vk, is_down, mods) => {
                native_session.active = true;
                native_session.last_active_time_ms = now_ms;
                return HookDispatchOutcome {
                    decision: HookQsDecision::PassThrough,
                    native_session,
                    yielded_to_native_switcher: true,
                };
            }
            _ => {}
        }
    }

    HookDispatchOutcome {
        decision,
        native_session,
        yielded_to_native_switcher: false,
    }
}

/// 纯函数：判断分屏浮层可见时是否应拦截鼠标滚轮切换布局（与 v1.7.25 1:1 对齐）。
#[inline]
pub const fn should_intercept_snap_wheel(
    overlay_visible: bool,
    wheel_switch_enabled: bool,
    has_multiple_layouts: bool,
    alt_down: bool,
    opacity_wheel_enabled: bool,
    wheel_delta: i16,
) -> Option<i32> {
    if !overlay_visible || !wheel_switch_enabled || !has_multiple_layouts || wheel_delta == 0 {
        return None;
    }
    if alt_down && opacity_wheel_enabled {
        return None;
    }
    if wheel_delta < 0 { Some(1) } else { Some(-1) }
}

/// 纯函数：零阻塞纯本地标题栏几何命中测试（Rule-R1 绝对禁止在 `WH_MOUSE_LL` 调 `SendMessageTimeoutW`）。
///
/// 规则：
/// - 必须具备 `WS_CAPTION` 且非最小化；
/// - 仅命中顶部标准标题栏高度带 `[top + top_inset .. top + top_inset + caption_height]`；
/// - 避开右上角最小化/最大化/关闭三按钮安全区 `[right - right_buttons_inset .. right]`；
/// - 避开左右 6px 缩放边框区，确保零误触。
#[inline]
#[allow(clippy::too_many_arguments)]
pub const fn is_point_in_local_titlebar_band(
    x: i32,
    y: i32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    has_caption: bool,
    is_minimized: bool,
    is_maximized: bool,
    caption_h: i32,
    frame_y: i32,
    right_buttons_w: i32,
) -> bool {
    if !has_caption || is_minimized || right <= left || bottom <= top {
        return false;
    }
    let width = right - left;
    if width < 120 {
        return false;
    }
    let top_inset = if is_maximized { frame_y } else { 0 };
    let band_top = top + top_inset;
    let band_bottom = band_top + caption_h + if is_maximized { 0 } else { frame_y };
    if y < band_top || y >= band_bottom {
        return false;
    }
    let side_guard = 6;
    let right_guard = if width > right_buttons_w + 64 {
        right_buttons_w
    } else {
        side_guard
    };
    x >= left + side_guard && x < right - right_guard
}

/// 纯函数：`Alt+拖拽` 240Hz 移动采样判定（使用 `wrapping_sub` 完美免疫 49.7 天 `u32` 回绕）。
#[inline]
pub const fn should_emit_alt_drag_move(now_ms: u32, last_sent_ms: u32, has_sent_any: bool) -> bool {
    !has_sent_any || now_ms.wrapping_sub(last_sent_ms) >= ALT_DRAG_MOVE_THROTTLE_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qs_mod_mask_matches_p3_constants_without_ctrl_alt_inversion() {
        let alt_only = EffectiveMods {
            alt: true,
            ctrl: false,
            shift: false,
            win: false,
        };
        assert_eq!(alt_only.to_qs_mod_mask(), QS_MOD_ALT);
        assert_eq!(QS_MOD_ALT, 1);

        let ctrl_only = EffectiveMods {
            alt: false,
            ctrl: true,
            shift: false,
            win: false,
        };
        assert_eq!(ctrl_only.to_qs_mod_mask(), QS_MOD_CTRL);
        assert_eq!(QS_MOD_CTRL, 2);

        let alt_shift = EffectiveMods {
            alt: true,
            ctrl: false,
            shift: true,
            win: false,
        };
        assert_eq!(alt_shift.to_qs_mod_mask(), QS_MOD_ALT | QS_MOD_SHIFT);
    }

    #[test]
    fn altgr_fake_lctrl_does_not_block_alt_tab_while_real_ctrl_alt_does() {
        let (m1, t1, s1) = update_phys_mods_state(
            0,
            0,
            0,
            VK_LCONTROL,
            ALTGR_FAKE_LCTRL_SCAN,
            0,
            1000,
            true,
            false,
        );
        let (m2, _, _) =
            update_phys_mods_state(m1, t1, s1, VK_RMENU, 0x38, LLKHF_EXTENDED_BIT, 1005, true, false);
        let eff = resolve_effective_mods(
            m2,
            LLKHF_ALTDOWN_BIT,
            AsyncModSnapshot {
                ralt: true,
                alt: true,
                lctrl: true,
                ..Default::default()
            },
        );
        assert!(eff.alt);
        assert!(!eff.ctrl, "AltGr companion LCtrl must not be treated as real Ctrl");

        // 真实 LCtrl + LAlt 必须识别为 ctrl=true，不劫持 Ctrl+Alt+Tab
        let (r1, rt1, rs1) = update_phys_mods_state(0, 0, 0, VK_LCONTROL, 0x1D, 0, 2000, true, false);
        let (r2, _, _) = update_phys_mods_state(r1, rt1, rs1, VK_LMENU, 0x38, 0, 2005, true, false);
        let eff_real = resolve_effective_mods(
            r2,
            LLKHF_ALTDOWN_BIT,
            AsyncModSnapshot {
                lalt: true,
                alt: true,
                lctrl: true,
                ..Default::default()
            },
        );
        assert!(eff_real.alt && eff_real.ctrl);
    }

    #[test]
    fn qs_open_no_activate_forwards_all_alpha_delete_fn_and_ctrl_commands() {
        let alt_mods = EffectiveMods {
            alt: true,
            ..Default::default()
        };
        // 按住 Alt 敲任意字母（如 'E'）必须以 QS_MOD_ALT=1 转发给 P3 拼音搜索，绝不按 Ctrl 拒收
        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                b'E' as u32,
                true,
                false,
                alt_mods,
                true,
                false,
                0,
                0,
                false,
                true,
                true,
                false,
                false,
            ),
            HookQsDecision::QuickSwitchKey {
                vk: b'E' as u16,
                mod_mask: QS_MOD_ALT,
            }
        );

        // 零抢焦态下 Delete / F4 / Ctrl+P / Ctrl+Z 均转发
        let plain = EffectiveMods::default();
        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                VK_DELETE, true, false, plain, true, false, 0, 0, false, true, false, false, false,
            ),
            HookQsDecision::QuickSwitchKey {
                vk: VK_DELETE as u16,
                mod_mask: 0,
            }
        );
        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                VK_F4, true, false, plain, true, false, 0, 0, false, true, false, false, false,
            ),
            HookQsDecision::QuickSwitchKey {
                vk: VK_F4 as u16,
                mod_mask: 0,
            }
        );
        let ctrl_only = EffectiveMods {
            ctrl: true,
            ..Default::default()
        };
        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                b'P' as u32,
                true,
                false,
                ctrl_only,
                true,
                false,
                0,
                0,
                false,
                true,
                false,
                false,
                false,
            ),
            HookQsDecision::QuickSwitchKey {
                vk: b'P' as u16,
                mod_mask: QS_MOD_CTRL,
            }
        );

        // 搜索框已锁焦（qs_search_locked=true）时普通字母必须放行给原生 IMM32 输入框
        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                b'E' as u32,
                true,
                false,
                plain,
                true,
                false,
                0,
                0,
                false,
                true,
                false,
                true,
                true,
            ),
            HookQsDecision::PassThrough
        );
    }

    #[test]
    fn jis_japanese_ime_hankaku_guard_yields_to_system_ime() {
        // 日语键盘布局 0x04110411 + 扫描码 0x29 -> 必须放行给日语 IME
        assert!(is_japanese_ime_hankaku_conflict(VK_OEM_3, 0x29, 0x0411_0411));
        // 英文/中文键盘布局 0x04090409 -> 不冲突
        assert!(!is_japanese_ime_hankaku_conflict(VK_OEM_3, 0x29, 0x0409_0409));
        // 处于日语 IME 冲突态时，Alt+` 放行不劫持
        let alt_mods = EffectiveMods {
            alt: true,
            ..Default::default()
        };
        assert_eq!(
            decide_quick_switch_hook_action_with_hotkey(
                VK_OEM_3,
                true,
                false,
                alt_mods,
                true,
                true,
                VK_OEM_3,
                SAME_APP_MOD_ALT,
                true,
                false,
                false,
                false,
                false,
            ),
            HookQsDecision::PassThrough
        );
    }

    #[test]
    fn local_titlebar_band_and_overlay_guards_work_without_sendmessage() {
        // 标准窗口 [100, 100, 1100, 700]，标题栏高 32px，框高 8px，右侧按钮区 140px
        assert!(is_point_in_local_titlebar_band(
            300, 118, 100, 100, 1100, 700, true, false, false, 32, 8, 140
        ));
        // 落在客户区正文 -> 绝不误触
        assert!(!is_point_in_local_titlebar_band(
            300, 160, 100, 100, 1100, 700, true, false, false, 32, 8, 140
        ));
        // 落在右上角关闭按钮区 -> 绝不误触
        assert!(!is_point_in_local_titlebar_band(
            1060, 118, 100, 100, 1100, 700, true, false, false, 32, 8, 140
        ));
        // 无标题栏窗 / 最小化窗 -> false
        assert!(!is_point_in_local_titlebar_band(
            300, 118, 100, 100, 1100, 700, false, false, false, 32, 8, 140
        ));
        assert!(is_tools3000_interactive_overlay_class("Tools3000_PinWindow"));
        assert!(is_tools3000_interactive_overlay_class("Tools3000_CaptureOverlay"));
        assert!(!is_tools3000_interactive_overlay_class("Notepad"));
    }

    #[test]
    fn alt_drag_throttle_handles_first_frame_240hz_and_u32_wraparound() {
        assert!(should_emit_alt_drag_move(1000, 1000, false));
        assert!(!should_emit_alt_drag_move(1003, 1000, true));
        assert!(should_emit_alt_drag_move(1004, 1000, true));
        // 49.7 天 u32 回绕测试
        assert!(should_emit_alt_drag_move(2, u32::MAX - 2, true));
    }
}
