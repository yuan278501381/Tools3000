//! 独立后台 MTA 线程四级异步 UIA/MSAA 子控件精细探测管线 (`element_detector/uia_worker.rs`)。
//!
//! 1:1 复刻 `main:src/capture/WindowElementDetector.cpp` 维度 2 + 维度 3：
//! 1. 后台独立 MTA 线程（`CoInitializeEx(COINIT_MULTITHREADED)`），`CUIAutomation8` -> `CUIAutomation`，
//!    `IUIAutomation2` `50ms` 连接超时 / `80ms` 事务超时，`ControlViewWalker` + 6 属性 `IUIAutomationCacheRequest`；
//! 2. 通道 1（未遮罩）：`ElementFromPointBuildCache` + `GetParentElementBuildCache` 反向父链回溯；
//! 3. 通道 2（遮罩免疫）：按需动态加载 `oleacc.dll` (`AccessibleObjectFromWindow`) -> `IAccessible::accHitTest`
//!    下钻（优先 `Chrome_RenderWidgetHostHWND` 内容子窗）-> `ElementFromIAccessibleBuildCache` 桥接 UIA 父链
//!    （失败回退纯 MSAA `get_accParent` 父链）；
//! 4. 通道 3（懒缓存空间剪枝 DFS）：会话级 `HashMap<u64, UiaCachedNode>` 懒缓存、最多 3 重叠分支穿透、
//!    `2px` 抗锯齿微缝兜底、`55ms` 总预算 + `is_partial_timeout` 防缓存毒化；
//! 5. 通道 4（冻屏视觉对齐与卡片补全）：浏览器/Electron 接通 `snap_browser_uia_rect_to_frozen_edges`，
//!    无障碍盲区 (`>= 280x200`) 触发 `detect_visual_card_region_at_point`（矩形度 `>= 0.90` & 周长比 `<= 1.14`）；
//! 6. 写入 4x4 量化 LRU 缓存后单槽投递并通过 `PostMessageW(notify_hwnd, CAPTURE_ELEMENT_REFINED_MSG, 0, gen)` 唤醒 UI。

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Instant;

use t3k_graphics::{ImageBuf, PixelFormat, RectI};
use t3k_logging::{t3k_error, t3k_warn};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RPC_E_CHANGED_MODE, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    IDispatch,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::System::Variant::{VARIANT, VT_DISPATCH, VT_I4};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IAccessible, IUIAutomation, IUIAutomation2,
    IUIAutomationCacheRequest, IUIAutomationElement, IUIAutomationTreeWalker, TreeScope_Element,
    UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId, UIA_IsOffscreenPropertyId,
    UIA_NamePropertyId, UIA_NativeWindowHandlePropertyId, UIA_ProcessIdPropertyId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetDesktopWindow, IsHungAppWindow, IsWindow, OBJID_CLIENT, PostMessageW, SMTO_ABORTIFHUNG,
    SMTO_BLOCK, SendMessageTimeoutW, WM_NULL,
};
use windows::core::{GUID, HRESULT, Interface, PCSTR, PCWSTR};

use super::edge_snap::{
    detect_visual_card_region_at_point, snap_browser_uia_rect_to_frozen_edges,
};
use super::policy::{
    DirectProbeSummary, UiaPathNodePolicyInput, evaluate_uia_path_node_policy,
    intersect_rect_i, is_concrete_leaf_uia_control_type, is_direct_probe_result_sufficient,
    is_generic_container_uia_control_type, is_interactive_leaf_uia_control_type,
    is_point_near_rect, map_msaa_role_id_to_uia_control_type, resolve_uia_control_corner_radius,
};
use super::win32_snapshot::{
    format_candidate_desc, is_any_capture_overlay_covering_point, sanitize_label_text,
    should_skip_deep_accessibility_probe_for_hwnd,
};
use super::{
    AsyncRefinedHierarchyResult, DetectedCandidateKind, DetectedElementCandidate,
    FrozenPointDetectionCache, HIERARCHY_DEFAULT_MAX_LAYERS, HIERARCHY_MIN_CANDIDATE_EDGE_PX,
    normalize_element_hierarchy_with_policy, should_cache_async_refine_result, uia_control_type,
};
use crate::multi_monitor::CAPTURE_ELEMENT_REFINED_MSG;

const MAX_UIA_DEPTH: usize = 28;
const MAX_PARENT_WALK_DEPTH: usize = 36;
const MAX_ACC_HIT_TEST_STEPS: usize = 32;
const MAX_ACC_SAME_SIZE_STREAK: usize = 4;
const MAX_UIA_CHILDREN_PER_NODE: usize = 160;
const MAX_UIA_SIBLINGS_INSPECTED: usize = 256;
const UIA_TIME_BUDGET_MS: u128 = 55;
const DIRECT_PROBE_BUDGET_MS: u128 = 30;
const WINDOW_PING_TIMEOUT_MS: u32 = 30;
const MAX_EMPTY_CONTAINER_RETRIES: u32 = 2;
const VISION_TRIGGER_MIN_W: i32 = 280;
const VISION_TRIGGER_MIN_H: i32 = 200;
const CHILDID_SELF: i32 = 0;

type FnAccessibleObjectFromWindow =
    unsafe extern "system" fn(HWND, u32, *const GUID, *mut *mut c_void) -> HRESULT;

fn resolve_accessible_object_from_window() -> Option<FnAccessibleObjectFromWindow> {
    static FN_PTR: OnceLock<Option<usize>> = OnceLock::new();
    let addr = (*FN_PTR.get_or_init(|| {
        let dll_w: Vec<u16> = "oleacc.dll\0".encode_utf16().collect();
        let hmod = unsafe {
            GetModuleHandleW(PCWSTR(dll_w.as_ptr()))
                .or_else(|_| {
                    LoadLibraryExW(PCWSTR(dll_w.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                })
                .ok()?
        };
        let proc =
            unsafe { GetProcAddress(hmod, PCSTR(c"AccessibleObjectFromWindow".as_ptr().cast())) }?;
        Some(proc as usize)
    }))?;
    Some(unsafe { std::mem::transmute::<usize, FnAccessibleObjectFromWindow>(addr) })
}

#[derive(Debug, Clone)]
pub(crate) struct AsyncProbeRequest {
    pub generation: u64,
    pub session_id: u64,
    pub notify_hwnd: u64,
    pub excluded_overlay_hwnds: Vec<u64>,
    pub top_hwnd: u64,
    pub preferred_entry_hwnd: u64,
    pub screen_pt: (i32, i32),
    pub virtual_origin: (i32, i32),
    pub screen_size: (i32, i32),
    pub top_local_bounds: RectI,
    pub skip_deep_uia: bool,
    pub enable_frozen_edge_snap: bool,
    pub base_sync_candidates: Vec<DetectedElementCandidate>,
    pub frozen_screen: Option<Arc<ImageBuf>>,
}

#[derive(Default)]
struct WorkerQueueState {
    shutdown: bool,
    clear_cache: bool,
    pending: Option<AsyncProbeRequest>,
}

pub(crate) struct AsyncUiaWorker {
    generation: Arc<AtomicU64>,
    session_id: Arc<AtomicU64>,
    queue: Arc<(Mutex<WorkerQueueState>, Condvar)>,
    ready_result: Arc<Mutex<Option<AsyncRefinedHierarchyResult>>>,
    point_cache: Arc<Mutex<FrozenPointDetectionCache>>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for AsyncUiaWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsyncUiaWorker")
            .field("running", &self.thread.is_some())
            .finish()
    }
}

impl AsyncUiaWorker {
    pub fn new(
        generation: Arc<AtomicU64>,
        session_id: Arc<AtomicU64>,
        point_cache: Arc<Mutex<FrozenPointDetectionCache>>,
    ) -> Self {
        Self {
            generation,
            session_id,
            queue: Arc::new((Mutex::new(WorkerQueueState::default()), Condvar::new())),
            ready_result: Arc::new(Mutex::new(None)),
            point_cache,
            thread: None,
        }
    }

    fn ensure_started(&mut self) {
        if self.thread.is_some() {
            return;
        }
        let generation_arc = Arc::clone(&self.generation);
        let sess = Arc::clone(&self.session_id);
        let queue = Arc::clone(&self.queue);
        let ready = Arc::clone(&self.ready_result);
        let cache = Arc::clone(&self.point_cache);
        let builder = std::thread::Builder::new().name("t3k-uia-detector".to_string());
        match builder.spawn(move || {
            worker_loop(generation_arc, sess, queue, ready, cache);
        }) {
            Ok(handle) => self.thread = Some(handle),
            Err(err) => t3k_error!("WindowElementDetector: failed to spawn MTA worker: {err}"),
        }
    }

    pub fn clear_session(&mut self) {
        if let Ok(mut slot) = self.ready_result.lock() {
            *slot = None;
        }
        let (lock, cv) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.pending = None;
            q.clear_cache = true;
            cv.notify_one();
        }
    }

    pub fn submit(&mut self, req: AsyncProbeRequest) {
        self.ensure_started();
        let (lock, cv) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.pending = Some(req);
            cv.notify_one();
        }
    }

    pub fn consume_ready(&self) -> Option<AsyncRefinedHierarchyResult> {
        let mut slot = self.ready_result.lock().ok()?;
        let res = slot.take()?;
        if res.generation != self.generation.load(Ordering::Acquire) || res.candidates.is_empty() {
            return None;
        }
        Some(res)
    }
}

impl Drop for AsyncUiaWorker {
    fn drop(&mut self) {
        let (lock, cv) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.shutdown = true;
            q.pending = None;
            q.clear_cache = true;
            cv.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

// ── 后台 MTA 线程核心实现 ────────────────────────────────────────────────────

struct ProbedUiaNode {
    screen_rect: RectI,
    control_type: i32,
    name: String,
}

struct UiaCachedNode {
    element: IUIAutomationElement,
    screen_rect: RectI,
    control_type: i32,
    name: String,
    children_loaded: bool,
    empty_retry_count: u32,
    children: Vec<UiaCachedNode>,
}

fn uia_control_type_label(ctrl_type: i32) -> &'static str {
    match ctrl_type {
        uia_control_type::BUTTON
        | uia_control_type::SPLIT_BUTTON
        | uia_control_type::HYPERLINK
        | uia_control_type::CHECK_BOX
        | uia_control_type::RADIO_BUTTON => "Button",
        uia_control_type::EDIT => "Input",
        uia_control_type::TEXT => "Label",
        uia_control_type::COMBO_BOX => "ComboBox",
        uia_control_type::LIST
        | uia_control_type::LIST_ITEM
        | uia_control_type::DATA_GRID
        | uia_control_type::DATA_ITEM
        | uia_control_type::TABLE => "List",
        uia_control_type::TREE | uia_control_type::TREE_ITEM => "TreeView",
        uia_control_type::TAB | uia_control_type::TAB_ITEM => "Tab",
        uia_control_type::TOOL_BAR
        | uia_control_type::MENU_BAR
        | uia_control_type::STATUS_BAR
        | uia_control_type::TITLE_BAR
        | uia_control_type::HEADER => "Toolbar",
        uia_control_type::WINDOW => "Window",
        _ => "Control",
    }
}

fn is_window_responsive_fast(hwnd: HWND) -> bool {
    if hwnd.0.is_null()
        || !unsafe { IsWindow(Some(hwnd)).as_bool() }
        || unsafe { IsHungAppWindow(hwnd).as_bool() }
    {
        return false;
    }
    let mut res = 0usize;
    unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            WINDOW_PING_TIMEOUT_MS,
            Some(&mut res),
        )
        .0 != 0
    }
}

fn create_uia_and_cache() -> Option<(
    IUIAutomation,
    IUIAutomationTreeWalker,
    IUIAutomationCacheRequest,
)> {
    let uia: IUIAutomation = unsafe {
        CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
    }
    .ok()?;
    if let Ok(uia2) = uia.cast::<IUIAutomation2>() {
        unsafe {
            let _ = uia2.SetConnectionTimeout(50);
            let _ = uia2.SetTransactionTimeout(80);
        }
    }
    let walker = unsafe { uia.ControlViewWalker() }.ok()?;
    let cache_req = unsafe { uia.CreateCacheRequest() }.ok()?;
    unsafe {
        let _ = cache_req.AddProperty(UIA_BoundingRectanglePropertyId);
        let _ = cache_req.AddProperty(UIA_ControlTypePropertyId);
        let _ = cache_req.AddProperty(UIA_NamePropertyId);
        let _ = cache_req.AddProperty(UIA_IsOffscreenPropertyId);
        let _ = cache_req.AddProperty(UIA_NativeWindowHandlePropertyId);
        let _ = cache_req.AddProperty(UIA_ProcessIdPropertyId);
        let _ = cache_req.SetTreeScope(TreeScope_Element);
    }
    Some((uia, walker, cache_req))
}

struct CachedElemProps {
    is_offscreen: bool,
    rect: Option<RectI>,
    control_type: i32,
    name: String,
    native_hwnd: u64,
    process_id: u32,
}

fn read_cached_elem_props(el: &IUIAutomationElement) -> CachedElemProps {
    let native_hwnd = unsafe { el.CachedNativeWindowHandle() }
        .map(|h| h.0 as usize as u64)
        .unwrap_or(0);
    let process_id = unsafe { el.CachedProcessId() }
        .map(|p| p.max(0) as u32)
        .unwrap_or(0);
    let is_offscreen = unsafe { el.CachedIsOffscreen() }
        .map(|b| b.as_bool())
        .unwrap_or(false);
    if is_offscreen {
        return CachedElemProps {
            is_offscreen: true,
            rect: None,
            control_type: 0,
            name: String::new(),
            native_hwnd,
            process_id,
        };
    }
    let rect = unsafe { el.CachedBoundingRectangle() }.ok().and_then(|r| {
        let out = RectI::new(r.left, r.top, r.right, r.bottom);
        (out.width() > 4 && out.height() > 4).then_some(out)
    });
    let control_type = unsafe { el.CachedControlType() }.map(|c| c.0).unwrap_or(0);
    let name = unsafe { el.CachedName() }
        .map(|b| sanitize_label_text(&String::from_utf16_lossy(&b), 14))
        .unwrap_or_default();
    CachedElemProps {
        is_offscreen,
        rect,
        control_type,
        name,
        native_hwnd,
        process_id,
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_parent_chain_from_uia_leaf(
    mut cur: IUIAutomationElement,
    walker: &IUIAutomationTreeWalker,
    cache_req: &IUIAutomationCacheRequest,
    req: &AsyncProbeRequest,
    top_screen_bounds: RectI,
    current_pid: u32,
    desktop_hwnd_token: u64,
    generation: &AtomicU64,
    start: Instant,
    budget_ms: u128,
) -> Vec<ProbedUiaNode> {
    let mut chain = Vec::new();
    for step in 0..MAX_PARENT_WALK_DEPTH {
        if req.generation != generation.load(Ordering::Acquire)
            || start.elapsed().as_millis() >= budget_ms
        {
            break;
        }
        let props = read_cached_elem_props(&cur);
        let is_excluded_overlay = props.native_hwnd != 0
            && req.excluded_overlay_hwnds.contains(&props.native_hwnd);
        if (props.process_id != 0 && props.process_id == current_pid)
            || is_excluded_overlay
            || (desktop_hwnd_token != 0 && props.native_hwnd == desktop_hwnd_token)
        {
            if step == 0 {
                chain.clear();
            }
            break;
        }
        if !props.is_offscreen
            && let Some(brc) = props.rect
        {
            if step == 0 && !is_point_near_rect(brc, req.screen_pt, 6) {
                return Vec::new();
            }
            let inter = intersect_rect_i(brc, top_screen_bounds);
            if inter.width() > 4 && inter.height() > 4 {
                chain.push(ProbedUiaNode {
                    screen_rect: brc,
                    control_type: props.control_type,
                    name: props.name,
                });
            }
        }
        if props.native_hwnd != 0 && props.native_hwnd == req.top_hwnd {
            break;
        }
        let Ok(parent) = (unsafe { walker.GetParentElementBuildCache(&cur, cache_req) }) else {
            break;
        };
        cur = parent;
    }
    chain
}

fn variant_child_id(child_id: i32) -> VARIANT {
    VARIANT::from(child_id)
}

fn acc_read_node_info(acc: &IAccessible, child_id: i32) -> Option<(RectI, i32, String)> {
    let var_self = variant_child_id(child_id);
    let mut lx = 0i32;
    let mut ly = 0i32;
    let mut lw = 0i32;
    let mut lh = 0i32;
    unsafe { acc.accLocation(&mut lx, &mut ly, &mut lw, &mut lh, &var_self) }.ok()?;
    let rc = RectI::from_xywh(lx, ly, lw, lh);
    let role = unsafe { acc.get_accRole(&var_self) }
        .ok()
        .and_then(|v| i32::try_from(&v).ok())
        .unwrap_or(0);
    let name = unsafe { acc.get_accName(&var_self) }
        .map(|b| sanitize_label_text(&String::from_utf16_lossy(&b), 14))
        .unwrap_or_default();
    Some((rc, role, name))
}

#[allow(clippy::too_many_arguments)]
fn probe_via_acc_hit_test(
    acc_fn: FnAccessibleObjectFromWindow,
    target_hwnd_token: u64,
    is_browser_child: bool,
    uia: &IUIAutomation,
    walker: &IUIAutomationTreeWalker,
    cache_req: &IUIAutomationCacheRequest,
    req: &AsyncProbeRequest,
    top_screen_bounds: RectI,
    current_pid: u32,
    desktop_hwnd_token: u64,
    generation: &AtomicU64,
    start: Instant,
    msaa_unsupported: &mut HashSet<u64>,
) -> Vec<ProbedUiaNode> {
    if target_hwnd_token == 0 || msaa_unsupported.contains(&target_hwnd_token) {
        return Vec::new();
    }
    let hwnd = HWND(target_hwnd_token as usize as *mut c_void);
    if !is_window_responsive_fast(hwnd) {
        return Vec::new();
    }
    let mut raw_acc: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { acc_fn(hwnd, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut raw_acc) };
    if hr.is_err() || raw_acc.is_null() {
        if !is_browser_child {
            msaa_unsupported.insert(target_hwnd_token);
        }
        return Vec::new();
    }
    let mut cur_acc: IAccessible = unsafe { IAccessible::from_raw(raw_acc) };
    let mut cur_child_id = CHILDID_SELF;
    let mut cur_area = acc_read_node_info(&cur_acc, CHILDID_SELF)
        .map(|(r, _, _)| (r.width().max(0) as i64) * (r.height().max(0) as i64))
        .unwrap_or(0);
    let mut same_size_streak = 0usize;

    for _ in 0..MAX_ACC_HIT_TEST_STEPS {
        if req.generation != generation.load(Ordering::Acquire)
            || start.elapsed().as_millis() >= DIRECT_PROBE_BUDGET_MS
        {
            break;
        }
        let Ok(var_hit) = (unsafe { cur_acc.accHitTest(req.screen_pt.0, req.screen_pt.1) }) else {
            break;
        };
        let vt = var_hit.vt();
        if vt == VT_DISPATCH {
            let Ok(disp) = IDispatch::try_from(&var_hit) else {
                break;
            };
            let Ok(child_acc) = disp.cast::<IAccessible>() else {
                break;
            };
            if child_acc.as_raw() == cur_acc.as_raw() {
                break;
            }
            let Some((child_rc, _, _)) = acc_read_node_info(&child_acc, CHILDID_SELF) else {
                break;
            };
            if !child_rc.is_valid() || !is_point_near_rect(child_rc, req.screen_pt, 6) {
                break;
            }
            let child_area = (child_rc.width() as i64) * (child_rc.height() as i64);
            if cur_area > 0 && child_area >= cur_area {
                same_size_streak += 1;
                if same_size_streak >= MAX_ACC_SAME_SIZE_STREAK {
                    break;
                }
            } else {
                same_size_streak = 0;
            }
            cur_acc = child_acc;
            cur_child_id = CHILDID_SELF;
            cur_area = child_area;
        } else if vt == VT_I4 {
            if let Ok(cid) = i32::try_from(&var_hit)
                && cid != CHILDID_SELF
                && cid > 0
            {
                cur_child_id = cid;
            }
            break;
        } else {
            break;
        }
    }

    if req.generation != generation.load(Ordering::Acquire) {
        return Vec::new();
    }

    // 首选桥接至 UIA ControlViewWalker，收集完整父链
    if let Ok(leaf_uia) =
        unsafe { uia.ElementFromIAccessibleBuildCache(&cur_acc, cur_child_id, cache_req) }
    {
        let chain = collect_parent_chain_from_uia_leaf(
            leaf_uia,
            walker,
            cache_req,
            req,
            top_screen_bounds,
            current_pid,
            desktop_hwnd_token,
            generation,
            start,
            UIA_TIME_BUDGET_MS,
        );
        if !chain.is_empty() {
            return chain;
        }
    }

    // 兜底：纯 MSAA `get_accParent` 父链回溯
    let mut chain = Vec::new();
    let mut walk_child_id = cur_child_id;
    for _ in 0..MAX_PARENT_WALK_DEPTH {
        if req.generation != generation.load(Ordering::Acquire)
            || start.elapsed().as_millis() >= UIA_TIME_BUDGET_MS
        {
            break;
        }
        if let Some((node_rc, role, name)) = acc_read_node_info(&cur_acc, walk_child_id)
            && node_rc.width() > 4
            && node_rc.height() > 4
        {
            let inter = intersect_rect_i(node_rc, top_screen_bounds);
            if inter.width() > 4 && inter.height() > 4 {
                chain.push(ProbedUiaNode {
                    screen_rect: node_rc,
                    control_type: map_msaa_role_id_to_uia_control_type(role),
                    name,
                });
            }
        }
        if walk_child_id != CHILDID_SELF {
            walk_child_id = CHILDID_SELF;
            continue;
        }
        let Ok(parent_disp) = (unsafe { cur_acc.accParent() }) else {
            break;
        };
        let Ok(parent_acc) = parent_disp.cast::<IAccessible>() else {
            break;
        };
        if parent_acc.as_raw() == cur_acc.as_raw() {
            break;
        }
        cur_acc = parent_acc;
    }
    chain
}

fn load_uia_children_if_needed(
    node: &mut UiaCachedNode,
    walker: &IUIAutomationTreeWalker,
    cache_req: &IUIAutomationCacheRequest,
    active_gen: u64,
    generation: &AtomicU64,
    start: Instant,
    timed_out: &mut bool,
) {
    if node.children_loaded {
        return;
    }
    let first = unsafe { walker.GetFirstChildElementBuildCache(&node.element, cache_req) };
    let Ok(mut current) = first else {
        let retryable = (is_generic_container_uia_control_type(node.control_type)
            || node.control_type == uia_control_type::WINDOW)
            && node.empty_retry_count < MAX_EMPTY_CONTAINER_RETRIES;
        if retryable {
            node.empty_retry_count += 1;
        } else {
            node.children_loaded = true;
        }
        return;
    };

    let mut loaded = Vec::new();
    let mut inspected = 0usize;
    let mut aborted_early = false;
    while loaded.len() < MAX_UIA_CHILDREN_PER_NODE && inspected < MAX_UIA_SIBLINGS_INSPECTED {
        inspected += 1;
        if active_gen != generation.load(Ordering::Acquire) {
            aborted_early = true;
            break;
        }
        if start.elapsed().as_millis() >= UIA_TIME_BUDGET_MS {
            *timed_out = true;
            aborted_early = true;
            break;
        }
        let props = read_cached_elem_props(&current);
        let need_more =
            loaded.len() + 1 < MAX_UIA_CHILDREN_PER_NODE && inspected < MAX_UIA_SIBLINGS_INSPECTED;
        let next = if need_more {
            unsafe { walker.GetNextSiblingElementBuildCache(&current, cache_req) }.ok()
        } else {
            None
        };
        if !props.is_offscreen
            && let Some(brc) = props.rect
        {
            loaded.push(UiaCachedNode {
                element: current,
                screen_rect: brc,
                control_type: props.control_type,
                name: props.name,
                children_loaded: false,
                empty_retry_count: 0,
                children: Vec::new(),
            });
        }
        let Some(nxt) = next else {
            break;
        };
        current = nxt;
    }

    if !aborted_early {
        node.children = loaded;
        node.children_loaded = true;
    } else if loaded.len() > node.children.len() {
        node.children = loaded;
    }
}

#[allow(clippy::too_many_arguments)]
fn run_cached_dfs_from_hwnd(
    entry_hwnd_token: u64,
    uia: &IUIAutomation,
    walker: &IUIAutomationTreeWalker,
    cache_req: &IUIAutomationCacheRequest,
    tree_cache: &mut HashMap<u64, UiaCachedNode>,
    req: &AsyncProbeRequest,
    generation: &AtomicU64,
    start: Instant,
    timed_out: &mut bool,
) -> Vec<ProbedUiaNode> {
    if entry_hwnd_token == 0 {
        return Vec::new();
    }
    let hwnd = HWND(entry_hwnd_token as usize as *mut c_void);
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return Vec::new();
    }
    if let std::collections::hash_map::Entry::Vacant(slot) = tree_cache.entry(entry_hwnd_token) {
        let Ok(root_el) = (unsafe { uia.ElementFromHandleBuildCache(hwnd, cache_req) }) else {
            return Vec::new();
        };
        let props = read_cached_elem_props(&root_el);
        slot.insert(UiaCachedNode {
            element: root_el,
            screen_rect: props.rect.unwrap_or_default(),
            control_type: props.control_type,
            name: props.name,
            children_loaded: false,
            empty_retry_count: 0,
            children: Vec::new(),
        });
    }
    let Some(root_node) = tree_cache.get_mut(&entry_hwnd_token) else {
        return Vec::new();
    };

    struct DfsState {
        best_path: Vec<ProbedUiaNode>,
        best_has_leaf: bool,
        best_min_area: i64,
        branch_budget: usize,
        timed_out: bool,
    }

    impl DfsState {
        fn commit(&mut self, cur_path: &[ProbedUiaNode]) {
            let Some(leaf) = cur_path.last() else {
                return;
            };
            let has_leaf = is_concrete_leaf_uia_control_type(leaf.control_type);
            let leaf_area = (leaf.screen_rect.width().max(0) as i64)
                * (leaf.screen_rect.height().max(0) as i64);
            let better = self.best_path.is_empty()
                || (has_leaf && !self.best_has_leaf)
                || (has_leaf == self.best_has_leaf && leaf_area < self.best_min_area)
                || (has_leaf == self.best_has_leaf
                    && leaf_area == self.best_min_area
                    && cur_path.len() > self.best_path.len());
            if better {
                self.best_path = cur_path
                    .iter()
                    .map(|n| ProbedUiaNode {
                        screen_rect: n.screen_rect,
                        control_type: n.control_type,
                        name: n.name.clone(),
                    })
                    .collect();
                self.best_has_leaf = has_leaf;
                self.best_min_area = leaf_area;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn dfs_hit(
        node: &mut UiaCachedNode,
        depth: usize,
        cur_path: &mut Vec<ProbedUiaNode>,
        state: &mut DfsState,
        walker: &IUIAutomationTreeWalker,
        cache_req: &IUIAutomationCacheRequest,
        req: &AsyncProbeRequest,
        generation: &AtomicU64,
        start: Instant,
    ) {
        if req.generation != generation.load(Ordering::Acquire) {
            return;
        }
        if start.elapsed().as_millis() >= UIA_TIME_BUDGET_MS {
            state.timed_out = true;
            state.commit(cur_path);
            return;
        }
        if depth >= MAX_UIA_DEPTH || state.branch_budget == 0 {
            state.commit(cur_path);
            return;
        }
        load_uia_children_if_needed(
            node,
            walker,
            cache_req,
            req.generation,
            generation,
            start,
            &mut state.timed_out,
        );

        let mut hit_indices: Vec<usize> = Vec::new();
        for (idx, child) in node.children.iter().enumerate() {
            let rc = child.screen_rect;
            if rc.is_valid()
                && req.screen_pt.0 >= rc.left
                && req.screen_pt.0 < rc.right
                && req.screen_pt.1 >= rc.top
                && req.screen_pt.1 < rc.bottom
            {
                hit_indices.push(idx);
            }
        }

        // 2px 抗锯齿微缝兜底（纯内存零 COM 开销）
        if hit_indices.is_empty() && !node.children.is_empty() {
            const LEAF_SLOP_PX: i32 = 2;
            let mut best_slop: Option<(usize, i32, i64)> = None;
            for (idx, child) in node.children.iter().enumerate() {
                if !is_concrete_leaf_uia_control_type(child.control_type) {
                    continue;
                }
                let rc = child.screen_rect;
                if !rc.is_valid() {
                    continue;
                }
                let dx = if req.screen_pt.0 < rc.left {
                    rc.left - req.screen_pt.0
                } else if req.screen_pt.0 >= rc.right {
                    req.screen_pt.0 - rc.right + 1
                } else {
                    0
                };
                let dy = if req.screen_pt.1 < rc.top {
                    rc.top - req.screen_pt.1
                } else if req.screen_pt.1 >= rc.bottom {
                    req.screen_pt.1 - rc.bottom + 1
                } else {
                    0
                };
                let dist = dx.max(dy);
                let area = (rc.width() as i64) * (rc.height() as i64);
                if dist <= LEAF_SLOP_PX {
                    let better = match best_slop {
                        None => true,
                        Some((_, bd, ba)) => dist < bd || (dist == bd && area < ba),
                    };
                    if better {
                        best_slop = Some((idx, dist, area));
                    }
                }
            }
            if let Some((idx, _, _)) = best_slop {
                hit_indices.push(idx);
            }
        }

        if hit_indices.is_empty() {
            state.commit(cur_path);
            return;
        }

        hit_indices.sort_by(|&ia, &ib| {
            let a = &node.children[ia];
            let b = &node.children[ib];
            let la = is_interactive_leaf_uia_control_type(a.control_type);
            let lb = is_interactive_leaf_uia_control_type(b.control_type);
            lb.cmp(&la).then_with(|| {
                let aa = (a.screen_rect.width() as i64) * (a.screen_rect.height() as i64);
                let ab = (b.screen_rect.width() as i64) * (b.screen_rect.height() as i64);
                aa.cmp(&ab)
            })
        });

        for &idx in hit_indices.iter().take(3) {
            if state.branch_budget == 0 {
                break;
            }
            state.branch_budget -= 1;
            let snap = ProbedUiaNode {
                screen_rect: node.children[idx].screen_rect,
                control_type: node.children[idx].control_type,
                name: node.children[idx].name.clone(),
            };
            cur_path.push(snap);
            dfs_hit(
                &mut node.children[idx],
                depth + 1,
                cur_path,
                state,
                walker,
                cache_req,
                req,
                generation,
                start,
            );
            cur_path.pop();
        }
    }

    let mut state = DfsState {
        best_path: Vec::new(),
        best_has_leaf: false,
        best_min_area: i64::MAX,
        branch_budget: 24,
        timed_out: false,
    };
    let mut cur_path = Vec::with_capacity(MAX_UIA_DEPTH);
    dfs_hit(
        root_node,
        0,
        &mut cur_path,
        &mut state,
        walker,
        cache_req,
        req,
        generation,
        start,
    );
    if state.timed_out {
        *timed_out = true;
    }

    if state.best_path.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(state.best_path.len() + 1);
    if root_node.screen_rect.width() > 4 && root_node.screen_rect.height() > 4 {
        out.push(ProbedUiaNode {
            screen_rect: root_node.screen_rect,
            control_type: root_node.control_type,
            name: root_node.name.clone(),
        });
    }
    out.extend(state.best_path);
    out
}

fn summarize_probed_path(
    path: &[ProbedUiaNode],
    virtual_origin: (i32, i32),
    top_local_bounds: RectI,
) -> DirectProbeSummary {
    let mut summary = DirectProbeSummary::default();
    let mut min_area = i64::MAX;
    for n in path {
        let dec = evaluate_uia_path_node_policy(
            UiaPathNodePolicyInput {
                screen_rect: n.screen_rect,
                control_type: n.control_type,
                has_name: !n.name.is_empty(),
                has_visual_border: false,
            },
            virtual_origin,
            top_local_bounds,
        );
        if !dec.keep {
            continue;
        }
        summary.valid_node_count += 1;
        let area = (dec.local_rect.width() as i64) * (dec.local_rect.height() as i64);
        if area > 0 && area < min_area {
            min_area = area;
        }
        if is_concrete_leaf_uia_control_type(n.control_type) {
            summary.has_leaf_control = true;
        }
    }
    if min_area != i64::MAX {
        summary.smallest_area = min_area;
    }
    summary
}

fn has_minimal_visual_border(frozen: &ImageBuf, rc: RectI) -> bool {
    let fw = frozen.width() as i32;
    let fh = frozen.height() as i32;
    if fw < 16 || fh < 16 {
        return false;
    }
    let cl = RectI::new(
        rc.left.clamp(0, fw),
        rc.top.clamp(0, fh),
        rc.right.clamp(0, fw),
        rc.bottom.clamp(0, fh),
    );
    let w = cl.width();
    let h = cl.height();
    if w < 16 || h < 16 {
        return false;
    }
    let luma_at = |x: i32, y: i32| -> i32 {
        let cx = x.clamp(0, fw - 1) as u32;
        let cy = y.clamp(0, fh - 1) as u32;
        let row = frozen.row(cy);
        match frozen.format() {
            PixelFormat::Gray8 => row[cx as usize] as i32,
            PixelFormat::Bgr8 => {
                let off = (cx as usize) * 3;
                (row[off] as i32 + (row[off + 1] as i32) * 2 + row[off + 2] as i32) >> 2
            }
            PixelFormat::Bgra8Straight | PixelFormat::Bgra8Premul => {
                let off = (cx as usize) * 4;
                (row[off] as i32 + (row[off + 1] as i32) * 2 + row[off + 2] as i32) >> 2
            }
        }
    };
    let mut samples = 0usize;
    let mut hits = 0usize;
    let step_x = (w / 16).max(1);
    let mut x = cl.left + 2;
    while x < cl.right - 2 {
        samples += 2;
        if (luma_at(x, cl.top - 1) - luma_at(x, cl.top + 1)).abs() >= 14 {
            hits += 1;
        }
        if (luma_at(x, cl.bottom - 2) - luma_at(x, cl.bottom)).abs() >= 14 {
            hits += 1;
        }
        x += step_x;
    }
    let step_y = (h / 16).max(1);
    let mut y = cl.top + 2;
    while y < cl.bottom - 2 {
        samples += 2;
        if (luma_at(cl.left - 1, y) - luma_at(cl.left + 1, y)).abs() >= 14 {
            hits += 1;
        }
        if (luma_at(cl.right - 2, y) - luma_at(cl.right, y)).abs() >= 14 {
            hits += 1;
        }
        y += step_y;
    }
    samples > 0 && hits * 100 >= samples * 18
}

fn worker_loop(
    generation: Arc<AtomicU64>,
    session_id: Arc<AtomicU64>,
    queue: Arc<(Mutex<WorkerQueueState>, Condvar)>,
    ready_result: Arc<Mutex<Option<AsyncRefinedHierarchyResult>>>,
    point_cache: Arc<Mutex<FrozenPointDetectionCache>>,
) {
    let hr_com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let should_uninit = hr_com.is_ok();
    if hr_com.is_err() && hr_com != RPC_E_CHANGED_MODE {
        t3k_warn!("WindowElementDetector: MTA CoInitializeEx failed: {hr_com:?}");
    }

    let uia_bundle = create_uia_and_cache();
    let acc_fn = resolve_accessible_object_from_window();
    let current_pid = unsafe { GetCurrentProcessId() };
    let desktop_hwnd_token = unsafe { GetDesktopWindow() }.0 as usize as u64;

    let mut uia_tree_cache: HashMap<u64, UiaCachedNode> = HashMap::new();
    let mut msaa_unsupported: HashSet<u64> = HashSet::new();

    loop {
        let (clear_cache, req_opt) = {
            let (lock, cv) = &*queue;
            let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            while !guard.shutdown && !guard.clear_cache && guard.pending.is_none() {
                guard = cv.wait(guard).unwrap_or_else(|p| p.into_inner());
            }
            if guard.shutdown {
                break;
            }
            let clr = std::mem::take(&mut guard.clear_cache);
            let req = guard.pending.take();
            (clr, req)
        };

        if clear_cache {
            uia_tree_cache.clear();
            msaa_unsupported.clear();
        }
        let Some(req) = req_opt else {
            continue;
        };
        if req.generation != generation.load(Ordering::Acquire) {
            continue;
        }

        let start = Instant::now();
        let mut merged = req.base_sync_candidates.clone();
        let mut is_partial_timeout = false;

        let top_hwnd = HWND(req.top_hwnd as usize as *mut c_void);
        let skip_uia = req.skip_deep_uia
            || uia_bundle.is_none()
            || req.top_hwnd == 0
            || !unsafe { IsWindow(Some(top_hwnd)).as_bool() }
            || should_skip_deep_accessibility_probe_for_hwnd(top_hwnd, "");

        if !skip_uia && let Some((ref uia, ref walker, ref cache_req)) = uia_bundle {
            let top_screen_bounds = RectI::new(
                req.top_local_bounds.left + req.virtual_origin.0,
                req.top_local_bounds.top + req.virtual_origin.1,
                req.top_local_bounds.right + req.virtual_origin.0,
                req.top_local_bounds.bottom + req.virtual_origin.1,
            );
            let top_window_area = (req.top_local_bounds.width().max(0) as i64)
                * (req.top_local_bounds.height().max(0) as i64);

            let mut probed_nodes: Vec<ProbedUiaNode> = Vec::new();
            let mut direct_sufficient = false;
            let mut dfs_timed_out = false;

            // 通道 1：遮罩未覆盖目标点时直接 ElementFromPointBuildCache + 反向父链回溯
            if !is_any_capture_overlay_covering_point(&req.excluded_overlay_hwnds, req.screen_pt)
                && let Ok(pt_el) = (unsafe {
                    uia.ElementFromPointBuildCache(
                        POINT {
                            x: req.screen_pt.0,
                            y: req.screen_pt.1,
                        },
                        cache_req,
                    )
                })
            {
                let chain = collect_parent_chain_from_uia_leaf(
                    pt_el,
                    walker,
                    cache_req,
                    &req,
                    top_screen_bounds,
                    current_pid,
                    desktop_hwnd_token,
                    &generation,
                    start,
                    DIRECT_PROBE_BUDGET_MS,
                );
                if !chain.is_empty() {
                    let sum =
                        summarize_probed_path(&chain, req.virtual_origin, req.top_local_bounds);
                    direct_sufficient = is_direct_probe_result_sufficient(sum, top_window_area);
                    probed_nodes = chain;
                }
            }

            // 通道 2：遮罩免疫 MSAA accHitTest -> ElementFromIAccessibleBuildCache 桥接
            if !direct_sufficient
                && req.generation == generation.load(Ordering::Acquire)
                && let Some(acc_fn) = acc_fn
            {
                let targets = [
                    (req.preferred_entry_hwnd, true),
                    (req.top_hwnd, false),
                ];
                for (target, is_browser_child) in targets {
                    if target == 0 || direct_sufficient {
                        continue;
                    }
                    if is_browser_child && target == req.top_hwnd {
                        continue;
                    }
                    let chain = probe_via_acc_hit_test(
                        acc_fn,
                        target,
                        is_browser_child,
                        uia,
                        walker,
                        cache_req,
                        &req,
                        top_screen_bounds,
                        current_pid,
                        desktop_hwnd_token,
                        &generation,
                        start,
                        &mut msaa_unsupported,
                    );
                    if !chain.is_empty() {
                        let sum =
                            summarize_probed_path(&chain, req.virtual_origin, req.top_local_bounds);
                        if is_direct_probe_result_sufficient(sum, top_window_area) {
                            probed_nodes = chain;
                            direct_sufficient = true;
                        } else if chain.len() > probed_nodes.len() {
                            probed_nodes = chain;
                        }
                    }
                }
            }

            // 通道 3：懒缓存空间剪枝 UIA DFS（55ms 预算）
            if !direct_sufficient && req.generation == generation.load(Ordering::Acquire) {
                if start.elapsed().as_millis() >= UIA_TIME_BUDGET_MS {
                    dfs_timed_out = true;
                } else {
                    let mut dfs_nodes = Vec::new();
                    let mut dfs_good = false;
                    if req.preferred_entry_hwnd != 0 && req.preferred_entry_hwnd != req.top_hwnd {
                        dfs_nodes = run_cached_dfs_from_hwnd(
                            req.preferred_entry_hwnd,
                            uia,
                            walker,
                            cache_req,
                            &mut uia_tree_cache,
                            &req,
                            &generation,
                            start,
                            &mut dfs_timed_out,
                        );
                        let sum = summarize_probed_path(
                            &dfs_nodes,
                            req.virtual_origin,
                            req.top_local_bounds,
                        );
                        dfs_good = is_direct_probe_result_sufficient(sum, top_window_area);
                    }
                    if !dfs_good && req.generation == generation.load(Ordering::Acquire) {
                        if start.elapsed().as_millis() >= UIA_TIME_BUDGET_MS {
                            dfs_timed_out = true;
                        } else {
                            let top_dfs = run_cached_dfs_from_hwnd(
                                req.top_hwnd,
                                uia,
                                walker,
                                cache_req,
                                &mut uia_tree_cache,
                                &req,
                                &generation,
                                start,
                                &mut dfs_timed_out,
                            );
                            if top_dfs.len() >= dfs_nodes.len() {
                                dfs_nodes = top_dfs;
                            }
                            let sum = summarize_probed_path(
                                &dfs_nodes,
                                req.virtual_origin,
                                req.top_local_bounds,
                            );
                            dfs_good = is_direct_probe_result_sufficient(sum, top_window_area);
                        }
                    }
                    if dfs_good {
                        direct_sufficient = true;
                    }
                    probed_nodes.extend(dfs_nodes);
                }
            }

            is_partial_timeout = dfs_timed_out && !direct_sufficient;

            // 通道 4a：路径节点策略评估 + 浏览器冻屏视觉边缘吸附
            let local_cursor = (
                req.screen_pt.0 - req.virtual_origin.0,
                req.screen_pt.1 - req.virtual_origin.1,
            );
            for node in probed_nodes {
                let approx_local = intersect_rect_i(
                    RectI::new(
                        node.screen_rect.left - req.virtual_origin.0,
                        node.screen_rect.top - req.virtual_origin.1,
                        node.screen_rect.right - req.virtual_origin.0,
                        node.screen_rect.bottom - req.virtual_origin.1,
                    ),
                    req.top_local_bounds,
                );
                let has_border = is_generic_container_uia_control_type(node.control_type)
                    && approx_local.width() > HIERARCHY_MIN_CANDIDATE_EDGE_PX
                    && approx_local.height() > HIERARCHY_MIN_CANDIDATE_EDGE_PX
                    && req
                        .frozen_screen
                        .as_deref()
                        .is_some_and(|img| has_minimal_visual_border(img, approx_local));

                let decision = evaluate_uia_path_node_policy(
                    UiaPathNodePolicyInput {
                        screen_rect: node.screen_rect,
                        control_type: node.control_type,
                        has_name: !node.name.is_empty(),
                        has_visual_border: has_border,
                    },
                    req.virtual_origin,
                    req.top_local_bounds,
                );
                if !decision.keep {
                    continue;
                }
                let final_rect = if req.enable_frozen_edge_snap
                    && let Some(frozen) = req.frozen_screen.as_deref()
                {
                    snap_browser_uia_rect_to_frozen_edges(
                        frozen,
                        decision.local_rect,
                        req.top_local_bounds,
                        local_cursor,
                    )
                    .unwrap_or(decision.local_rect)
                } else {
                    decision.local_rect
                };
                merged.push(DetectedElementCandidate {
                    rect: final_rect,
                    description: format_candidate_desc(
                        uia_control_type_label(node.control_type),
                        &node.name,
                        final_rect,
                    ),
                    corner_radius: resolve_uia_control_corner_radius(final_rect, node.control_type),
                    kind: DetectedCandidateKind::UiaElement,
                    z_priority: decision.z_priority,
                    is_container_fallback: decision.is_container_fallback,
                    uia_control_type: node.control_type,
                });
            }
        }

        if req.generation != generation.load(Ordering::Acquire) {
            continue;
        }

        let mut normalized = normalize_element_hierarchy_with_policy(
            merged,
            req.screen_size.0,
            req.screen_size.1,
            HIERARCHY_DEFAULT_MAX_LAYERS,
        );

        // 维度 3：无障碍盲区视觉卡片补全（矩形度 >= 0.90 & 周长比 <= 1.14 & 四边 >= 68% 连续性）
        if let Some(innermost) = normalized.first() {
            let is_large_blank = innermost.rect.width() >= VISION_TRIGGER_MIN_W
                && innermost.rect.height() >= VISION_TRIGGER_MIN_H
                && !matches!(
                    innermost.kind,
                    DetectedCandidateKind::MonitorDisplay | DetectedCandidateKind::VirtualDesktop
                );
            if is_large_blank && let Some(frozen) = req.frozen_screen.as_deref() {
                let local_pt = (
                    req.screen_pt.0 - req.virtual_origin.0,
                    req.screen_pt.1 - req.virtual_origin.1,
                );
                if let Some(card_rect) =
                    detect_visual_card_region_at_point(frozen, local_pt, innermost.rect)
                {
                    normalized.push(DetectedElementCandidate {
                        rect: card_rect,
                        description: format_candidate_desc("Control", "", card_rect),
                        corner_radius: 4.0,
                        kind: DetectedCandidateKind::VisionRegion,
                        z_priority: DetectedCandidateKind::VisionRegion.default_priority(),
                        is_container_fallback: false,
                        uia_control_type: 0,
                    });
                    normalized = normalize_element_hierarchy_with_policy(
                        normalized,
                        req.screen_size.0,
                        req.screen_size.1,
                        HIERARCHY_DEFAULT_MAX_LAYERS,
                    );
                }
            }
        }

        if req.generation != generation.load(Ordering::Acquire) {
            continue;
        }

        let elapsed_ms = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
        let result = AsyncRefinedHierarchyResult {
            generation: req.generation,
            top_hwnd_token: req.top_hwnd,
            query_screen_pt: req.screen_pt,
            candidates: normalized,
            is_partial_timeout,
            elapsed_ms,
            uia_faulted: false,
        };

        if should_cache_async_refine_result(&result)
            && req.session_id == session_id.load(Ordering::Acquire)
            && let Ok(mut cache) = point_cache.lock()
            && req.session_id == session_id.load(Ordering::Acquire)
        {
            cache.put(req.top_hwnd, req.screen_pt, result.candidates.clone());
        }

        if let Ok(mut slot) = ready_result.lock() {
            *slot = Some(result);
        }

        if req.notify_hwnd != 0 {
            let notify = HWND(req.notify_hwnd as usize as *mut c_void);
            if unsafe { IsWindow(Some(notify)).as_bool() } {
                unsafe {
                    let _ = PostMessageW(
                        Some(notify),
                        CAPTURE_ELEMENT_REFINED_MSG,
                        WPARAM(0),
                        LPARAM(req.generation as isize),
                    );
                }
            }
        }
    }

    // 显式在 CoUninitialize 之前释放全部 UIA COM 对象，杜绝跨公寓析构
    uia_tree_cache.clear();
    drop(uia_bundle);
    if should_uninit {
        unsafe {
            CoUninitialize();
        }
    }
}
