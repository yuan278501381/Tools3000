//! 资源管理器 / Directory Opus 文件列表区直接打字直唤 Tools3000 全局搜索并锁定当前目录
//! (`explorer_type_to_search.rs`)。
//!
//! 1:1 复刻 `main:src/common/search_protocol/ExplorerTypeToSearchPolicy.h` 与
//! `main:src/ui/ExplorerTypeToSearchBridge.{h,cpp}`：
//! - 默认严格关闭 (`/search/explorerTypeToSearch = false`)，尊重原生首字母跳选肌肉记忆；
//! - 挂载 `KeyboardSlotKind::ExplorerType` (槽 7)，热路径 `<0.2ms` 零阻塞（0 COM / 0 UIA / 0 磁盘 I/O）；
//! - 严格保护 Explorer (`CabinetWClass`/`ExploreWClass` + `DirectUIHWND`/`SysListView32` under `SHELLDLL_DefView`)
//!   与 DOpus (`dopus.lister` + `dopus.filedisplay`) 的焦点/插入符/菜单态/行内重命名/地址栏/搜索框；
//! - 260ms 突发聚合（上限 16 字符）+ 配对 `WM_KEYUP` 吞键；
//! - 异步离钩线程探测活跃目录，严格遵守 `DEMAND_START` 仅在用户显式打字时按需唤醒搜索服务。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::json;
use t3k_app::{P1RuntimeCoordinator, ResidentRole};
use t3k_config::{ConfigStore, constants::WILDCARD_NOTIFICATION_KEY};
use t3k_hooks::constants::{
    TAG_INTERNAL_KB, TAG_REMAPPER_OUTPUT, VK_CAPITAL, VK_CONTROL, VK_LWIN, VK_MENU, VK_OEM_MINUS,
    VK_RWIN, VK_SHIFT, VK_SPACE,
};
use t3k_hooks::{KeyboardSlotKind, input_context_bits};
use t3k_ipc::{HostEnvelope, MessageBridge, OutboundPriority};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_search::SearchLifecycleTrigger;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GUI_INMENUMODE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE, GUITHREADINFO, GetAncestor,
    GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetParent, GetWindowThreadProcessId,
    IsIconic, IsWindow,
};

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount64() -> u64;
}

/// 默认严格关闭：100% 尊重 Windows 资源管理器原生首字母定位肌肉记忆。
pub const DEFAULT_EXPLORER_TYPE_TO_SEARCH_ENABLED: bool = false;

const VK_PROCESSKEY: u32 = 0xE5;
const VK_DIGIT_0: u32 = 0x30;
const VK_DIGIT_9: u32 = 0x39;
const VK_KEY_A: u32 = 0x41;
const VK_KEY_Z: u32 = 0x5A;

const MAX_SUPPRESSED_VK_SLOTS: usize = 8;
const MAX_BURST_CHARS: usize = 16;
const BURST_JOIN_WINDOW_MS: u64 = 260;

/// 纯策略判定上下文（零 Win32 句柄耦合，支持 100% 离线确定性单测）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExplorerTypeToSearchContext {
    pub feature_enabled: bool,
    pub setting_enabled: bool,
    pub is_key_down: bool,
    pub is_injected: bool,
    pub ctrl_down: bool,
    pub alt_down: bool,
    pub win_down: bool,
    pub shift_down: bool,
    pub caps_lock_on: bool,
    pub is_explorer_host_window: bool,
    pub is_file_list_focus: bool,
    pub is_fullscreen_bypassed: bool,
    pub is_own_overlay_foreground: bool,
}

/// 纯策略判定结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExplorerTypeToSearchDecision {
    pub should_trigger: bool,
    pub starter_char: Option<char>,
}

/// 严格白名单：仅匹配 Windows 资源管理器主窗口（排除桌面 `Progman`/`WorkerW` 与 `#32770` 对话框）。
#[inline]
pub fn is_explorer_host_window_class(root_class_name: &str) -> bool {
    root_class_name.eq_ignore_ascii_case("CabinetWClass")
        || root_class_name.eq_ignore_ascii_case("ExploreWClass")
}

/// 匹配 Directory Opus 主窗口 (`dopus.lister`)。
#[inline]
pub fn is_dopus_host_window_class(root_class_name: &str) -> bool {
    root_class_name.eq_ignore_ascii_case("dopus.lister")
}

/// 严格排除可能承载文本输入、重命名、地址栏、搜索框或弹出菜单的控件类名。
pub fn is_explorer_text_input_or_popup_class(class_name: &str) -> bool {
    if class_name.is_empty() {
        return true;
    }
    let lower = class_name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "edit"
            | "combobox"
            | "comboboxex32"
            | "autosuggestbox"
            | "searcheditboxwrapperclass"
            | "breadcrumb parent"
            | "toolbarwindow32"
            | "systreeview32"
            | "windows.ui.core.corewindow"
            | "xamlexplorerhostislandwindow"
            | "windows.ui.input.inputsite.windowclass"
            | "#32768"
    ) || lower.starts_with("richedit")
}

/// 识别 Directory Opus 路径栏 / 地址栏 / 面包屑编辑控件类。
pub fn is_dopus_path_control_class(class_name: &str) -> bool {
    let lower = class_name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "dopus.pathfield"
            | "dopus.locationbar"
            | "dopus.breadcrumb"
            | "dopus.breadcrumbs"
            | "dopus.addressbar"
            | "dopus.edit"
    )
}

/// 识别 Directory Opus 非文件列表控件类（目录树/预览窗格/元信息/查找/FAYT/行内重命名等）。
pub fn is_dopus_non_list_control_class(class_name: &str) -> bool {
    if is_explorer_text_input_or_popup_class(class_name) || is_dopus_path_control_class(class_name)
    {
        return true;
    }
    let lower = class_name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "dopus.tree"
            | "dopus.viewpane"
            | "dopus.metapane"
            | "dopus.findfield"
            | "dopus.searchfield"
            | "dopus.fayt"
            | "dopus.utilitypanel"
            | "dopus.commandfield"
    ) || lower.starts_with("dopus.inlinerename")
}

/// 判断焦点控件是否位于 Explorer 的文件列表视图内部（`DirectUIHWND`/`SysListView32` 且祖先含 `SHELLDLL_DefView`）。
pub fn is_explorer_file_list_focus(
    focus_class_name: &str,
    ancestor_classes: &[&str],
    has_active_caret: bool,
    in_menu_mode: bool,
) -> bool {
    if has_active_caret || in_menu_mode {
        return false;
    }
    if is_explorer_text_input_or_popup_class(focus_class_name) {
        return false;
    }
    let is_file_list_leaf = focus_class_name.eq_ignore_ascii_case("DirectUIHWND")
        || focus_class_name.eq_ignore_ascii_case("SysListView32");
    if !is_file_list_leaf {
        return false;
    }
    let mut has_shell_def_view = false;
    for anc in ancestor_classes {
        if is_explorer_text_input_or_popup_class(anc) {
            return false;
        }
        if anc.eq_ignore_ascii_case("SHELLDLL_DefView") {
            has_shell_def_view = true;
        }
    }
    has_shell_def_view
}

/// 判断焦点控件是否位于 Directory Opus 文件列表区 (`dopus.filedisplay`、无插入符、非菜单态、无非列表祖先)。
pub fn is_dopus_file_list_focus(
    focus_class_name: &str,
    ancestor_classes: &[&str],
    has_active_caret: bool,
    in_menu_mode: bool,
) -> bool {
    if has_active_caret || in_menu_mode {
        return false;
    }
    if !focus_class_name.eq_ignore_ascii_case("dopus.filedisplay") {
        return false;
    }
    for anc in ancestor_classes {
        if is_dopus_non_list_control_class(anc) {
            return false;
        }
    }
    true
}

/// 解析直接打字起始字符（严格放行空格给 QuickLook、放行 `VK_PROCESSKEY` 给 IME、仅接受纯字母/数字/`-`/`_`）。
pub const fn resolve_explorer_direct_type_starter_char(
    vk_code: u32,
    shift_down: bool,
    caps_lock_on: bool,
) -> Option<char> {
    if vk_code == VK_SPACE || vk_code == VK_PROCESSKEY {
        return None;
    }
    if vk_code >= VK_KEY_A && vk_code <= VK_KEY_Z {
        let upper = shift_down != caps_lock_on;
        let base = if upper { b'A' } else { b'a' };
        return Some((base + (vk_code - VK_KEY_A) as u8) as char);
    }
    if vk_code >= VK_DIGIT_0 && vk_code <= VK_DIGIT_9 {
        if shift_down {
            return None;
        }
        return Some((b'0' + (vk_code - VK_DIGIT_0) as u8) as char);
    }
    if vk_code == VK_OEM_MINUS {
        return Some(if shift_down { '_' } else { '-' });
    }
    None
}

/// 单一事实源总判定：是否应拦截该首击并呼出 Tools3000 搜索（锁定当前目录）。
pub const fn evaluate_explorer_type_to_search(
    vk_code: u32,
    ctx: &ExplorerTypeToSearchContext,
) -> ExplorerTypeToSearchDecision {
    if !ctx.feature_enabled || !ctx.setting_enabled {
        return ExplorerTypeToSearchDecision {
            should_trigger: false,
            starter_char: None,
        };
    }
    if !ctx.is_key_down || ctx.is_injected {
        return ExplorerTypeToSearchDecision {
            should_trigger: false,
            starter_char: None,
        };
    }
    if ctx.ctrl_down || ctx.alt_down || ctx.win_down {
        return ExplorerTypeToSearchDecision {
            should_trigger: false,
            starter_char: None,
        };
    }
    if ctx.is_fullscreen_bypassed || ctx.is_own_overlay_foreground {
        return ExplorerTypeToSearchDecision {
            should_trigger: false,
            starter_char: None,
        };
    }
    if !ctx.is_explorer_host_window || !ctx.is_file_list_focus {
        return ExplorerTypeToSearchDecision {
            should_trigger: false,
            starter_char: None,
        };
    }
    match resolve_explorer_direct_type_starter_char(vk_code, ctx.shift_down, ctx.caps_lock_on) {
        Some(ch) => ExplorerTypeToSearchDecision {
            should_trigger: true,
            starter_char: Some(ch),
        },
        None => ExplorerTypeToSearchDecision {
            should_trigger: false,
            starter_char: None,
        },
    }
}

#[derive(Default)]
struct BurstState {
    pending_chars: String,
    pending_explorer_hwnd: usize,
}

/// 资源管理器直接打字直唤搜索运行期桥接器（槽 7 `KeyboardSlotKind::ExplorerType`）。
pub struct ExplorerTypeToSearchBridge {
    installed: AtomicBool,
    feature_enabled: AtomicBool,
    setting_enabled: AtomicBool,
    auto_bypass_fullscreen: AtomicBool,
    dispatch_in_flight: AtomicBool,
    last_burst_tick_ms: AtomicU64,
    suppressed_vks: [AtomicU32; MAX_SUPPRESSED_VK_SLOTS],
    burst: Mutex<BurstState>,
    coordinator: Arc<P1RuntimeCoordinator>,
    config: Arc<ConfigStore>,
    bridge: Arc<MessageBridge>,
}

impl ExplorerTypeToSearchBridge {
    /// 安装桥接器、订阅配置热更新并挂载 `KeyboardSlotKind::ExplorerType` (槽 7)。
    pub fn install(
        coordinator: Arc<P1RuntimeCoordinator>,
        config: Arc<ConfigStore>,
        bridge: Arc<MessageBridge>,
    ) -> Arc<Self> {
        let inst = Arc::new(Self {
            installed: AtomicBool::new(true),
            feature_enabled: AtomicBool::new(true),
            setting_enabled: AtomicBool::new(DEFAULT_EXPLORER_TYPE_TO_SEARCH_ENABLED),
            auto_bypass_fullscreen: AtomicBool::new(true),
            dispatch_in_flight: AtomicBool::new(false),
            last_burst_tick_ms: AtomicU64::new(0),
            suppressed_vks: std::array::from_fn(|_| AtomicU32::new(0)),
            burst: Mutex::new(BurstState::default()),
            coordinator: Arc::clone(&coordinator),
            config: Arc::clone(&config),
            bridge,
        });
        inst.sync_from_config();

        let cfg_watch = Arc::clone(&inst);
        let _ = config.on_change(move |key| {
            if key.is_empty()
                || key == WILDCARD_NOTIFICATION_KEY
                || key == "/search"
                || key.starts_with("/search/")
                || key == "/plugins/search/enabled"
            {
                cfg_watch.sync_from_config();
            }
        });

        let hook_inst = Arc::clone(&inst);
        coordinator.arbitrator().set_keyboard_slot(
            KeyboardSlotKind::ExplorerType,
            input_context_bits::DEFAULT_KEYBOARD_BYPASS_MASK
                | input_context_bits::CAPTURE_OVERLAY
                | input_context_bits::CAPTURE_FREEZE
                | input_context_bits::SCROLL_OVERLAY
                | input_context_bits::QUICK_SWITCH_ACTIVE,
            Some(Arc::new(move |ev| {
                hook_inst.handle_low_level_key(ev.vk_code, ev.is_key_up, ev.is_injected, ev.extra_info)
            })),
        );

        t3k_info!(
            "ExplorerTypeToSearchBridge 已挂载 KeyboardSlotKind::ExplorerType (enabled={}, setting={})",
            inst.feature_enabled.load(Ordering::Acquire),
            inst.setting_enabled.load(Ordering::Acquire)
        );
        inst
    }

    pub fn sync_from_config(&self) {
        let search_en = self
            .config
            .get_value("/search/enabled")
            .and_then(|v| v.as_bool())
            .or_else(|| {
                self.config
                    .get_value("/plugins/search/enabled")
                    .and_then(|v| v.as_bool())
            })
            .unwrap_or(true);
        let setting_en = self
            .config
            .get_value("/search/explorerTypeToSearch")
            .and_then(|v| v.as_bool())
            .unwrap_or(DEFAULT_EXPLORER_TYPE_TO_SEARCH_ENABLED);
        let bypass_fs = self
            .config
            .get_value("/search/autoBypassFullscreen")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        self.feature_enabled.store(search_en, Ordering::Release);
        self.setting_enabled.store(setting_en, Ordering::Release);
        self.auto_bypass_fullscreen
            .store(bypass_fs, Ordering::Release);
    }

    pub fn uninstall(&self) {
        if !self.installed.swap(false, Ordering::AcqRel) {
            return;
        }
        self.coordinator
            .arbitrator()
            .set_keyboard_slot(KeyboardSlotKind::ExplorerType, 0, None);
        for slot in &self.suppressed_vks {
            slot.store(0, Ordering::Release);
        }
        if let Ok(mut g) = self.burst.lock() {
            g.pending_chars.clear();
            g.pending_explorer_hwnd = 0;
        }
        self.dispatch_in_flight.store(false, Ordering::Release);
    }

    fn record_suppressed_vk(&self, vk: u32) {
        if vk == 0 {
            return;
        }
        for slot in &self.suppressed_vks {
            if slot.load(Ordering::Acquire) == vk {
                return;
            }
        }
        for slot in &self.suppressed_vks {
            if slot
                .compare_exchange(0, vk, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return;
            }
        }
        self.suppressed_vks[0].store(vk, Ordering::Release);
    }

    fn consume_suppressed_vk(&self, vk: u32) -> bool {
        if vk == 0 {
            return false;
        }
        for slot in &self.suppressed_vks {
            if slot
                .compare_exchange(vk, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return true;
            }
        }
        false
    }

    fn handle_low_level_key(
        self: &Arc<Self>,
        vk: u32,
        is_key_up: bool,
        is_injected: bool,
        extra_info: usize,
    ) -> bool {
        if !self.installed.load(Ordering::Acquire) {
            return false;
        }
        if extra_info == TAG_INTERNAL_KB || extra_info == TAG_REMAPPER_OUTPUT {
            return false;
        }
        if is_key_up {
            return self.consume_suppressed_vk(vk);
        }
        if is_injected {
            return false;
        }
        if !self.feature_enabled.load(Ordering::Acquire)
            || !self.setting_enabled.load(Ordering::Acquire)
        {
            return false;
        }

        let (ctrl_down, alt_down, win_down, shift_down, caps_lock_on) = unsafe {
            let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
            let alt = (GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000) != 0;
            let win = ((GetAsyncKeyState(VK_LWIN as i32) as u16
                | GetAsyncKeyState(VK_RWIN as i32) as u16)
                & 0x8000)
                != 0;
            let shift = (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
            let caps = (GetKeyState(VK_CAPITAL as i32) as u16 & 0x0001) != 0;
            (ctrl, alt, win, shift, caps)
        };
        if ctrl_down || alt_down || win_down {
            return false;
        }

        // 极速快路径：非可打印起始字符 10ns 内退出，绝不调用 Win32 窗口查询
        if resolve_explorer_direct_type_starter_char(vk, shift_down, caps_lock_on).is_none() {
            return false;
        }

        let fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() || !unsafe { IsWindow(Some(fg)).as_bool() } {
            return false;
        }
        let root_cand = unsafe { GetAncestor(fg, GA_ROOT) };
        let fg_root = if !root_cand.0.is_null() && unsafe { IsWindow(Some(root_cand)).as_bool() } {
            root_cand
        } else {
            fg
        };
        if unsafe { IsIconic(fg_root).as_bool() } {
            return false;
        }

        let root_cls = query_class_name_win32(fg_root);
        let is_explorer_host = is_explorer_host_window_class(&root_cls);
        let is_dopus_host = !is_explorer_host && is_dopus_host_window_class(&root_cls);
        if !is_explorer_host && !is_dopus_host {
            return false;
        }

        let fg_tid = unsafe { GetWindowThreadProcessId(fg_root, None) };
        if fg_tid == 0 {
            return false;
        }
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(fg_tid, &mut gti) }.is_err() || gti.hwndFocus.0.is_null() {
            return false;
        }

        let has_active_caret = !gti.hwndCaret.0.is_null();
        let menu_flags = GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0 | GUI_SYSTEMMENUMODE.0;
        let in_menu_mode = (gti.flags.0 & menu_flags) != 0;

        let focus_cls = query_class_name_win32(gti.hwndFocus);
        if focus_cls.is_empty() {
            return false;
        }

        let mut anc_owned: Vec<String> = Vec::with_capacity(6);
        let mut cur = unsafe { GetParent(gti.hwndFocus) }.unwrap_or_default();
        while !cur.0.is_null() && cur != fg_root && anc_owned.len() < 6 {
            let cls = query_class_name_win32(cur);
            if !cls.is_empty() {
                anc_owned.push(cls);
            }
            cur = unsafe { GetParent(cur) }.unwrap_or_default();
        }
        let anc_refs: Vec<&str> = anc_owned.iter().map(String::as_str).collect();

        let is_file_list = if is_explorer_host {
            is_explorer_file_list_focus(&focus_cls, &anc_refs, has_active_caret, in_menu_mode)
        } else {
            is_dopus_file_list_focus(&focus_cls, &anc_refs, has_active_caret, in_menu_mode)
        };

        let ctx = ExplorerTypeToSearchContext {
            feature_enabled: true,
            setting_enabled: true,
            is_key_down: true,
            is_injected: false,
            ctrl_down,
            alt_down,
            win_down,
            shift_down,
            caps_lock_on,
            is_explorer_host_window: is_explorer_host || is_dopus_host,
            is_file_list_focus: is_file_list,
            is_fullscreen_bypassed: false,
            is_own_overlay_foreground: false,
        };
        let decision = evaluate_explorer_type_to_search(vk, &ctx);
        let Some(starter_char) = decision.starter_char else {
            return false;
        };
        if !decision.should_trigger {
            return false;
        }

        // 记录配对按键并吞掉此次首击，阻止资源管理器原生首字母跳选
        self.record_suppressed_vk(vk);

        let now_ms = unsafe { GetTickCount64() };
        let fg_root_raw = fg_root.0 as usize;
        let need_spawn = {
            let mut g = self.burst.lock().unwrap_or_else(|p| p.into_inner());
            let prev_tick = self.last_burst_tick_ms.load(Ordering::Acquire);
            if prev_tick == 0
                || now_ms < prev_tick
                || now_ms.saturating_sub(prev_tick) > BURST_JOIN_WINDOW_MS
                || g.pending_explorer_hwnd != fg_root_raw
            {
                g.pending_chars.clear();
                g.pending_explorer_hwnd = fg_root_raw;
            }
            if g.pending_chars.len() < MAX_BURST_CHARS {
                g.pending_chars.push(starter_char);
            }
            self.last_burst_tick_ms.store(now_ms, Ordering::Release);
            !self.dispatch_in_flight.swap(true, Ordering::AcqRel)
        };

        if need_spawn {
            let this = Arc::clone(self);
            let _ = thread::Builder::new()
                .name("t3k-explorer-type-search".to_string())
                .spawn(move || this.dispatch_burst_async(fg_root_raw));
        }
        true
    }

    fn dispatch_burst_async(&self, explorer_root_hwnd: usize) {
        if self.auto_bypass_fullscreen.load(Ordering::Acquire) && explorer_root_hwnd != 0 {
            let root_cls = query_class_name_win32(HWND(explorer_root_hwnd as *mut c_void));
            if t3k_app::keycast_bridge::is_keycast_fullscreen_exclusive(
                explorer_root_hwnd,
                &root_cls,
                "",
            ) {
                let mut g = self.burst.lock().unwrap_or_else(|p| p.into_inner());
                g.pending_chars.clear();
                g.pending_explorer_hwnd = 0;
                self.dispatch_in_flight.store(false, Ordering::Release);
                return;
            }
        }

        // 在后台 STA 线程探测 Explorer / Directory Opus 当前活动目录
        let detected_folder = t3k_dialog::Win32ExplorerTracker::new()
            .detect_active_folder_for_window(explorer_root_hwnd)
            .unwrap_or_default();

        let burst_query = {
            let mut g = self.burst.lock().unwrap_or_else(|p| p.into_inner());
            let q = std::mem::take(&mut g.pending_chars);
            g.pending_explorer_hwnd = 0;
            self.dispatch_in_flight.store(false, Ordering::Release);
            q
        };

        if burst_query.is_empty() || !self.feature_enabled.load(Ordering::Acquire) {
            return;
        }

        let now_ms = unsafe { GetTickCount64() };
        // 严格遵守 DEMAND_START：仅在用户显式于文件列表区直接打字呼出搜索时按需唤醒搜索服务
        let _ = self.coordinator.registry().ensure_resident(
            ResidentRole::SearchService,
            None,
            Some(SearchLifecycleTrigger::ExplicitUserQuery),
            true,
            now_ms,
        );
        if let Err(err) = self.coordinator.registry().ensure_resident(
            ResidentRole::GpuiHost,
            Some(Arc::clone(&self.bridge)),
            Some(SearchLifecycleTrigger::ExplicitUserQuery),
            false,
            now_ms,
        ) {
            t3k_warn!("ExplorerTypeToSearch 拉起 GpuiHost 失败: {err}");
            return;
        }
        let _ = self
            .coordinator
            .registry()
            .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
        let _ = self.coordinator.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::cmd(
                "search",
                "show",
                json!({
                    "initialQuery": burst_query,
                    "folderScope": detected_folder,
                    "syncFolderScope": true,
                    "source": "ExplorerTypeToSearch",
                }),
            ),
            OutboundPriority::ControlHigh,
        );
    }
}

fn query_class_name_win32(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 96];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_setting_is_disabled_and_starter_chars_match_policy() {
        const { assert!(!DEFAULT_EXPLORER_TYPE_TO_SEARCH_ENABLED) };
        assert_eq!(resolve_explorer_direct_type_starter_char(VK_SPACE, false, false), None);
        assert_eq!(resolve_explorer_direct_type_starter_char(VK_PROCESSKEY, false, false), None);
        assert_eq!(resolve_explorer_direct_type_starter_char(VK_KEY_A, false, false), Some('a'));
        assert_eq!(resolve_explorer_direct_type_starter_char(VK_KEY_A, true, false), Some('A'));
        assert_eq!(resolve_explorer_direct_type_starter_char(VK_KEY_A, true, true), Some('a'));
        assert_eq!(resolve_explorer_direct_type_starter_char(VK_DIGIT_0, false, false), Some('0'));
        assert_eq!(resolve_explorer_direct_type_starter_char(VK_DIGIT_0, true, false), None);
        assert_eq!(resolve_explorer_direct_type_starter_char(VK_OEM_MINUS, false, false), Some('-'));
        assert_eq!(resolve_explorer_direct_type_starter_char(VK_OEM_MINUS, true, false), Some('_'));
    }

    #[test]
    fn explorer_and_dopus_focus_guards_protect_rename_caret_and_menus() {
        assert!(is_explorer_host_window_class("CabinetWClass"));
        assert!(is_explorer_host_window_class("ExploreWClass"));
        assert!(!is_explorer_host_window_class("Progman"));
        assert!(is_dopus_host_window_class("dopus.lister"));

        assert!(is_explorer_file_list_focus(
            "DirectUIHWND",
            &["SHELLDLL_DefView", "ShellTabWindowClass"],
            false,
            false
        ));
        assert!(!is_explorer_file_list_focus(
            "DirectUIHWND",
            &["SHELLDLL_DefView"],
            true,
            false
        ));
        assert!(!is_explorer_file_list_focus(
            "DirectUIHWND",
            &["SHELLDLL_DefView"],
            false,
            true
        ));
        assert!(!is_explorer_file_list_focus(
            "Edit",
            &["SHELLDLL_DefView"],
            false,
            false
        ));
        assert!(!is_explorer_file_list_focus(
            "DirectUIHWND",
            &["SysTreeView32", "SHELLDLL_DefView"],
            false,
            false
        ));

        assert!(is_dopus_file_list_focus("dopus.filedisplay", &["dopus.lister"], false, false));
        assert!(!is_dopus_file_list_focus("dopus.tree", &["dopus.lister"], false, false));
        assert!(!is_dopus_file_list_focus(
            "dopus.filedisplay",
            &["dopus.inlinerename.edit"],
            false,
            false
        ));
    }

    #[test]
    fn evaluate_respects_feature_setting_modifiers_and_focus() {
        let mut ctx = ExplorerTypeToSearchContext {
            feature_enabled: true,
            setting_enabled: true,
            is_key_down: true,
            is_explorer_host_window: true,
            is_file_list_focus: true,
            ..Default::default()
        };
        let hit = evaluate_explorer_type_to_search(VK_KEY_A, &ctx);
        assert!(hit.should_trigger);
        assert_eq!(hit.starter_char, Some('a'));

        ctx.ctrl_down = true;
        assert!(!evaluate_explorer_type_to_search(VK_KEY_A, &ctx).should_trigger);
        ctx.ctrl_down = false;
        ctx.setting_enabled = false;
        assert!(!evaluate_explorer_type_to_search(VK_KEY_A, &ctx).should_trigger);
    }
}
