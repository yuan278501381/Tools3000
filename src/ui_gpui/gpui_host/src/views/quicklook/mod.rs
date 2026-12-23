// ─────────────────────────────────────────────────────────────────────────────
// quicklook/mod.rs — Tools3000 GPUI 0.3.0 世界级原生 QuickLook 快速预览总控视图
//
// 架构亮点（彻底消灭全软件最后一个 WebView2 子进程！）：
//   1. 全 21 类文件格式 1:1 复刻并 14 项全面超越：
//      图片(SVG resvg/旋转/翻转/棋盘格/复制/贴图/OCR)、代码(18+语言高亮/Ctrl+F/行号/换行/2MB扩容)、
//      Markdown(GFM渲染↔源码/代码块复制)、Excel多Sheet+CSV(搜索/单元复制/表格↔源码)、
//      Word(图文混排)、PPTX(缩略导航+备注)、PDF(突破6页上限无限按需高清渲染)、
//      DXF 矢量 CAD(GPU PathBuilder+图层)、3D STL/OBJ(双光源轨道+线框)、
//      压缩包(搜索/解压/单条目二级预览)、文件夹(2000项排序+点击钻取+面包屑返回)、
//      字体(瀑布流/TTC切换/可变轴)、音频(Win32 MCI 原生真播放+进度Seek+音量)、
//      视频(FFmpeg 5帧胶片条+大帧检视)、PE/LNK/4KB 三栏Hex+文件占用解锁；
//   2. 与 GPUI 搜索窗同进程 0ms 零延迟联动，彻底根治 WebView2 时代的焦点/热键断链；
//   3. 100% 色彩管理 (ICC) + 4 材质 + 8 宝石强调色 + 150% DPI 亚像素锐利 + 400ms 失焦宽限期。
// ─────────────────────────────────────────────────────────────────────────────

pub mod audio_player;
pub mod cad_3d_canvas;
pub mod code_markdown;
mod helpers;
pub mod image_canvas;
pub mod office_pdf;
pub mod scroll_view;
pub mod structured_views;
pub mod types;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{
    div, point, px, AppContext as _, Context, Entity, FocusHandle, Focusable, FontWeight, Image,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Render, ScrollEvent, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollbarAxis;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{
    self, h_dir, icon_arrow_back, icon_chevron_back, icon_chevron_forward, is_rtl, ltr_isolate,
    RtlStyledExt,
};
use crate::theme_bridge::{
    cached_mono_font_family, find_accent_spec, hex_alpha, GpuiPalette,
};
use crate::ui_primitives::{
    desktop_status_bar, flat_divider, segmented_item, segmented_track, t3k_input,
    titlebar_clickable, truncated_text_with_tooltip, BTN_H_COMPACT, R_CHIP, R_CONTROL,
};
use crate::views::quicklook::audio_player::NativeAudioPlayer;
use crate::views::quicklook::helpers::{
    build_offline_fallback_payload, compute_quicklook_poll_interval, footer_key_hint, ql_icon_btn,
    ql_tool_pill, resolve_local_sibling, should_keep_pdf_cached_page, strip_html_tags_readable,
    QUICKLOOK_POLL_ACTIVE_MS, QUICKLOOK_POLL_HIDDEN_MS,
};
use crate::views::quicklook::cad_3d_canvas::{
    build_dxf_canvas_view, build_mesh_3d_canvas_view, DxfViewState, Model3dViewState,
};
use crate::views::quicklook::code_markdown::{
    build_highlighted_code_line, find_matching_line_indices, parse_markdown_blocks,
    render_markdown_document, CodeLang, MdBlock,
};
use crate::views::quicklook::image_canvas::{
    build_image_stage_view, build_tall_image_scroll_view, load_and_transform_image_bg, ImageBgMode,
    LoadedImageFrame,
};
use crate::views::quicklook::office_pdf::{
    render_pdf_pages_view, render_presentation_view, render_spreadsheet_table_view,
};
use crate::views::quicklook::scroll_view::{
    apply_keyboard_scroll, compute_find_match_scroll_offset_y, is_tall_scroll_image,
    ql_overlay_scrollbar, ql_scroll_frame, reset_scroll_handle, ScrollNavCommand,
};
use crate::views::quicklook::structured_views::{
    render_archive_browser_view, render_audio_player_view, render_binary_inspector_view,
    render_folder_browser_view, render_font_preview_view, render_video_preview_view, FolderSortBy,
};
use crate::views::quicklook::types::{
    compute_quicklook_titlebar_layout, compute_quicklook_window_size_dip,
    decode_data_uri_to_gpui_image, parse_csv_table, QuickLookPayload, QuickLookTitlebarInput,
    SpreadsheetSheet, VideoProbeData,
};
use crate::window_shell::{
    find_own_window_hwnd_u64, fit_quicklook_window_on_cursor_monitor, hide_own_window_by_title,
    set_own_window_topmost, should_auto_dismiss_quicklook, toggle_own_window_maximized,
};

pub const QUICKLOOK_WINDOW_TITLE: &str = "Tools3000 QuickLook";
const SEARCH_WINDOW_TITLE_REF: &str = "Tools3000 搜索";
const QUICKLOOK_HIDE_HEAVY_RELEASE_SECS: u64 = 10;

enum AsyncQlMsg {
    PayloadReady {
        seq: u64,
        payload: QuickLookPayload,
    },
    ImageReady {
        seq: u64,
        frame: Option<LoadedImageFrame>,
    },
    PdfPageReady {
        seq: u64,
        page_idx: u32,
        image: Option<Arc<Image>>,
        total_pages: u32,
    },
    VideoProbeReady {
        seq: u64,
        probe: VideoProbeData,
        frames: HashMap<usize, Arc<Image>>,
    },
    SiblingResolved {
        seq: u64,
        path: String,
    },
    ArchiveExtracted {
        ok: bool,
        extracted_file: Option<String>,
        output_dir: Option<String>,
        error: Option<String>,
    },
    Notice(String),
}

pub struct QuickLookAppView {
    dark: bool,
    accent: String,
    surface_material: crate::theme_bridge::SurfaceMaterial,
    last_locale_code: String,
    focus_handle: FocusHandle,
    find_input: Entity<InputState>,

    // 核心加载与导航状态
    current_path: String,
    nav_stack: Vec<String>, // 文件夹钻取 / 压缩包二级预览 / LNK 目标跳转返回栈
    payload: QuickLookPayload,
    loading: bool,
    load_seq: u64,
    pinned: bool,
    visible: bool,
    shown_at: Instant,
    hidden_at: Option<Instant>,
    heavy_cache_released: bool,
    last_periodic_at: Instant,
    user_resized_in_session: bool,
    last_known_win_size: (f32, f32),

    // 图像交互态
    loaded_image: Option<LoadedImageFrame>,
    tall_image_scroll_mode: bool,
    image_scale: f32,
    image_pan_x: f32,
    image_pan_y: f32,
    image_dragging: bool,
    image_drag_start: (f32, f32),
    image_pan_start: (f32, f32),
    image_rotate_deg: u16,
    image_flip_h: bool,
    image_flip_v: bool,
    image_bg_mode: ImageBgMode,
    image_page_idx: usize,
    last_img_click_at: Option<Instant>,

    // 代码 / Markdown / HTML / CSV / Hex 视图状态
    code_lines: Vec<String>,
    md_blocks: Vec<MdBlock>,
    embed_image_cache: HashMap<usize, Arc<Image>>,
    csv_sheet: Option<SpreadsheetSheet>,
    code_font_size: f32,
    word_wrap: bool,
    show_line_numbers: bool,
    markdown_source_mode: bool,
    csv_source_mode: bool,
    html_text_mode: bool,
    show_hex_dump: bool,
    office_native_mode: bool,
    find_bar_open: bool,
    find_query: String,
    find_matches: Vec<usize>,
    find_active_idx: usize,

    // Excel / PPTX / PDF / 文件夹 / 压缩包 / 字体 状态
    active_sheet_idx: usize,
    active_slide_idx: usize,
    show_slide_notes: bool,
    pdf_active_page: u32,
    pdf_zoom: f32,
    pdf_page_cache: HashMap<u32, Arc<Image>>,
    pdf_loading_pages: HashSet<u32>,
    folder_sort: FolderSortBy,
    archive_extracting: bool,
    active_font_face: usize,

    // CAD DXF / 3D Mesh 状态
    dxf_state: DxfViewState,
    mesh_state: Model3dViewState,

    // 原生音频播放器 + 视频探针
    audio_player: NativeAudioPlayer,
    audio_pos_ms: u64,
    audio_dur_ms: u64,
    audio_playing: bool,
    video_probe: Option<VideoProbeData>,
    video_probing: bool,
    video_frame_images: HashMap<usize, Arc<Image>>,
    video_poster_image: Option<Arc<Image>>,
    video_selected_frame: usize,

    // 统一滚动句柄（主内容区 + PPT 侧栏 + DXF 图层浮层）
    content_scroll: ScrollHandle,
    ppt_sidebar_scroll: ScrollHandle,
    dxf_layers_scroll: ScrollHandle,

    // 临时 Toast 提示
    toast_notice: Option<(String, Instant)>,

    // 异步回包通道
    async_tx: Sender<AsyncQlMsg>,
    async_rx: Receiver<AsyncQlMsg>,
}

impl Focusable for QuickLookAppView {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl QuickLookAppView {
    pub fn new(
        initial_path: String,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let find_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("页内搜索 / 过滤关键词…"))
        });
        let (async_tx, async_rx) = mpsc::channel();

        cx.subscribe_in(&find_input, window, |this, state, event: &InputEvent, _w, cx| {
            if let InputEvent::Change = event {
                let q = state.read(cx).value().to_string();
                this.on_find_query_changed(q, cx);
            }
        })
        .detach();

        // 自适应节拍异步消息泵：活跃加载/播放期 16ms、静态可见 120ms、隐藏态 500ms（告别 60Hz 永久空转）
        cx.spawn(async move |this, cx| {
            let mut next_delay = Duration::from_millis(QUICKLOOK_POLL_ACTIVE_MS);
            loop {
                cx.background_executor().timer(next_delay).await;
                let mut computed_delay = Duration::from_millis(QUICKLOOK_POLL_HIDDEN_MS);
                let alive = this.update(cx, |view, cx| {
                    view.drain_async_messages(cx);
                    if view.last_periodic_at.elapsed() >= Duration::from_millis(240) {
                        view.last_periodic_at = Instant::now();
                        view.poll_periodic_tasks(cx);
                    }
                    computed_delay = view.desired_poll_interval();
                });
                if alive.is_err() {
                    break;
                }
                next_delay = computed_delay;
            }
        })
        .detach();

        let mut view = Self {
            dark,
            accent,
            surface_material: crate::theme_bridge::current_surface_material(),
            last_locale_code: i18n::locale_code(),
            focus_handle,
            find_input,
            current_path: String::new(),
            nav_stack: Vec::new(),
            payload: QuickLookPayload::default(),
            loading: false,
            load_seq: 0,
            pinned: false,
            visible: true,
            shown_at: Instant::now(),
            hidden_at: None,
            heavy_cache_released: false,
            last_periodic_at: Instant::now(),
            user_resized_in_session: false,
            last_known_win_size: (920.0, 660.0),
            loaded_image: None,
            tall_image_scroll_mode: false,
            image_scale: 1.0,
            image_pan_x: 0.0,
            image_pan_y: 0.0,
            image_dragging: false,
            image_drag_start: (0.0, 0.0),
            image_pan_start: (0.0, 0.0),
            image_rotate_deg: 0,
            image_flip_h: false,
            image_flip_v: false,
            image_bg_mode: ImageBgMode::Checkerboard,
            image_page_idx: 0,
            last_img_click_at: None,
            code_lines: Vec::new(),
            md_blocks: Vec::new(),
            embed_image_cache: HashMap::new(),
            csv_sheet: None,
            code_font_size: 13.0,
            word_wrap: false,
            show_line_numbers: true,
            markdown_source_mode: false,
            csv_source_mode: false,
            html_text_mode: false,
            show_hex_dump: false,
            office_native_mode: false,
            find_bar_open: false,
            find_query: String::new(),
            find_matches: Vec::new(),
            find_active_idx: 0,
            active_sheet_idx: 0,
            active_slide_idx: 0,
            show_slide_notes: false,
            pdf_active_page: 0,
            pdf_zoom: 1.0,
            pdf_page_cache: HashMap::new(),
            pdf_loading_pages: HashSet::new(),
            folder_sort: FolderSortBy::Name,
            archive_extracting: false,
            active_font_face: 0,
            dxf_state: DxfViewState::default(),
            mesh_state: Model3dViewState::default(),
            audio_player: NativeAudioPlayer::new(),
            audio_pos_ms: 0,
            audio_dur_ms: 0,
            audio_playing: false,
            video_probe: None,
            video_probing: false,
            video_frame_images: HashMap::new(),
            video_poster_image: None,
            video_selected_frame: 0,
            content_scroll: ScrollHandle::new(),
            ppt_sidebar_scroll: ScrollHandle::new(),
            dxf_layers_scroll: ScrollHandle::new(),
            toast_notice: None,
            async_tx,
            async_rx,
        };

        if !initial_path.trim().is_empty() {
            view.load_file(initial_path, false, false, cx);
        }
        window.focus(&view.focus_handle, cx);
        view
    }

    pub fn sync_appearance_from_host(
        &mut self,
        dark: bool,
        accent: String,
        material: crate::theme_bridge::SurfaceMaterial,
        cx: &mut Context<Self>,
    ) {
        if self.dark == dark && self.accent == accent && self.surface_material == material {
            return;
        }
        self.dark = dark;
        self.accent = accent;
        self.surface_material = material;
        cx.notify();
    }

    pub fn show_file(
        &mut self,
        path: String,
        keep_center: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.visible = true;
        self.shown_at = Instant::now();
        self.hidden_at = None;
        self.heavy_cache_released = false;
        if !keep_center {
            self.user_resized_in_session = false;
            self.nav_stack.clear();
        }
        self.load_file(path, keep_center, false, cx);
        window.focus(&self.focus_handle, cx);
        self.sync_state_to_cpp();
        cx.notify();
    }

    pub fn hide_self(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.hidden_at = Some(Instant::now());
        self.heavy_cache_released = false;
        self.pinned = false;
        self.audio_player.close();
        self.audio_playing = false;
        self.find_bar_open = false;
        self.nav_stack.clear();
        if self.office_native_mode {
            self.office_native_mode = false;
            let hwnd = find_own_window_hwnd_u64(QUICKLOOK_WINDOW_TITLE);
            call_rpc_fire_and_forget(
                "quicklook",
                "quicklook.setOfficeViewModeForHwnd",
                json!({ "native": false, "hwnd": hwnd, "path": "" }),
            );
        }
        self.sync_state_to_cpp();
        cx.spawn(async move |_, _| {
            let _ = set_own_window_topmost(QUICKLOOK_WINDOW_TITLE, false);
            let _ = hide_own_window_by_title(QUICKLOOK_WINDOW_TITLE);
        })
        .detach();
        cx.notify();
    }

    pub fn step_sibling(&mut self, delta: i32, cx: &mut Context<Self>) {
        if self.current_path.is_empty() {
            return;
        }
        if is_ipc_connected() {
            let seq = self.load_seq;
            let base = self.current_path.clone();
            let tx = self.async_tx.clone();
            call_rpc(
                "quicklook",
                "quicklook.stepSibling",
                json!({ "path": base, "delta": delta }),
                move |val| {
                    if let Some(p) = val.get("path").and_then(Value::as_str) {
                        if !p.is_empty() {
                            let _ = tx.send(AsyncQlMsg::SiblingResolved {
                                seq,
                                path: p.to_string(),
                            });
                        }
                    }
                },
            );
        } else if let Some(next) = resolve_local_sibling(&self.current_path, delta) {
            self.load_file(next, true, false, cx);
        }
    }

    fn load_file(&mut self, path: String, keep_center: bool, push_history: bool, cx: &mut Context<Self>) {
        let trimmed = path.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if push_history && !self.current_path.is_empty() && self.current_path != trimmed {
            self.nav_stack.push(self.current_path.clone());
        }

        // 切文件立刻重置瞬态并停止旧音频/旧 COM 宿主
        self.audio_player.close();
        self.audio_playing = false;
        self.audio_pos_ms = 0;
        self.audio_dur_ms = 0;
        if self.office_native_mode {
            self.office_native_mode = false;
            let hwnd = find_own_window_hwnd_u64(QUICKLOOK_WINDOW_TITLE);
            call_rpc_fire_and_forget(
                "quicklook",
                "quicklook.setOfficeViewModeForHwnd",
                json!({ "native": false, "hwnd": hwnd, "path": "" }),
            );
        }

        self.load_seq = self.load_seq.wrapping_add(1);
        let seq = self.load_seq;
        self.current_path = trimmed.clone();
        self.loading = true;
        self.loaded_image = None;
        self.tall_image_scroll_mode = false;
        self.image_scale = 1.0;
        reset_scroll_handle(&self.content_scroll);
        reset_scroll_handle(&self.ppt_sidebar_scroll);
        reset_scroll_handle(&self.dxf_layers_scroll);
        self.image_pan_x = 0.0;
        self.image_pan_y = 0.0;
        self.image_rotate_deg = 0;
        self.image_flip_h = false;
        self.image_flip_v = false;
        self.image_page_idx = 0;
        self.code_lines.clear();
        self.md_blocks.clear();
        self.embed_image_cache.clear();
        self.csv_sheet = None;
        self.markdown_source_mode = false;
        self.csv_source_mode = false;
        self.html_text_mode = false;
        self.show_hex_dump = false;
        self.find_matches.clear();
        self.find_active_idx = 0;
        self.active_sheet_idx = 0;
        self.active_slide_idx = 0;
        self.show_slide_notes = false;
        self.pdf_active_page = 0;
        self.pdf_zoom = 1.0;
        self.pdf_page_cache.clear();
        self.pdf_loading_pages.clear();
        self.dxf_state = DxfViewState::default();
        self.mesh_state = Model3dViewState::default();
        self.video_probe = None;
        self.video_probing = false;
        self.video_frame_images.clear();
        self.video_poster_image = None;
        self.video_selected_frame = 0;

        let file_name = Path::new(&trimmed)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&trimmed)
            .to_string();
        self.payload = QuickLookPayload {
            exists: true,
            loading: true,
            path: trimmed.clone(),
            name: file_name,
            ..Default::default()
        };

        let tx = self.async_tx.clone();
        let req_path = trimmed.clone();
        if is_ipc_connected() {
            call_rpc(
                "quicklook",
                "quicklook.inspect",
                json!({ "path": req_path, "maxTextBytes": 262144 }),
                move |val| {
                    let payload = if val.is_object() {
                        QuickLookPayload::from_json(&val)
                    } else {
                        build_offline_fallback_payload(&req_path)
                    };
                    let _ = tx.send(AsyncQlMsg::PayloadReady { seq, payload });
                },
            );
        } else {
            std::thread::spawn(move || {
                let payload = build_offline_fallback_payload(&req_path);
                let _ = tx.send(AsyncQlMsg::PayloadReady { seq, payload });
            });
        }

        let _ = keep_center;
        self.sync_state_to_cpp();
        cx.notify();
    }

    fn reload_large_text(&mut self, cx: &mut Context<Self>) {
        if self.current_path.is_empty() || !is_ipc_connected() {
            return;
        }
        let seq = self.load_seq;
        let req_path = self.current_path.clone();
        let tx = self.async_tx.clone();
        self.push_toast(i18n::tr_zh_str("正在加载更大文本片段（最高 2 MB）…"));
        call_rpc(
            "quicklook",
            "quicklook.inspect",
            json!({ "path": req_path, "maxTextBytes": 2 * 1024 * 1024 }),
            move |val| {
                if val.is_object() {
                    let _ = tx.send(AsyncQlMsg::PayloadReady {
                        seq,
                        payload: QuickLookPayload::from_json(&val),
                    });
                }
            },
        );
        cx.notify();
    }

    fn drain_async_messages(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        while let Ok(msg) = self.async_rx.try_recv() {
            match msg {
                AsyncQlMsg::PayloadReady { seq, payload } => {
                    if seq != self.load_seq {
                        continue;
                    }
                    self.apply_loaded_payload(payload, cx);
                    changed = true;
                }
                AsyncQlMsg::ImageReady { seq, frame } => {
                    if seq != self.load_seq {
                        continue;
                    }
                    if let Some(ref f) = frame {
                        self.tall_image_scroll_mode = is_tall_scroll_image(f.width, f.height);
                        reset_scroll_handle(&self.content_scroll);
                        if f.width > 0 && f.height > 0 && !self.user_resized_in_session {
                            self.fit_window_async("image", f.width, f.height, false, true, cx);
                        }
                    } else {
                        self.tall_image_scroll_mode = false;
                    }
                    self.loaded_image = frame;
                    changed = true;
                }
                AsyncQlMsg::PdfPageReady {
                    seq,
                    page_idx,
                    image,
                    total_pages,
                } => {
                    if seq != self.load_seq {
                        continue;
                    }
                    self.pdf_loading_pages.remove(&page_idx);
                    if total_pages > 0 {
                        self.payload.pdf_page_count = total_pages;
                    }
                    if let Some(arc) = image {
                        self.pdf_page_cache.insert(page_idx, arc);
                        self.prune_pdf_page_cache();
                    }
                    changed = true;
                }
                AsyncQlMsg::VideoProbeReady { seq, probe, frames } => {
                    if seq != self.load_seq {
                        continue;
                    }
                    self.video_probing = false;
                    self.video_probe = Some(probe);
                    self.video_frame_images = frames;
                    self.video_selected_frame = 0;
                    changed = true;
                }
                AsyncQlMsg::SiblingResolved { seq, path } => {
                    if seq != self.load_seq || path.is_empty() || path == self.current_path {
                        continue;
                    }
                    self.load_file(path, true, false, cx);
                    changed = true;
                }
                AsyncQlMsg::ArchiveExtracted {
                    ok,
                    extracted_file,
                    output_dir,
                    error,
                } => {
                    self.archive_extracting = false;
                    if ok {
                        if let Some(f) = extracted_file {
                            self.push_toast(i18n::tr_zh_str(
                                "已提取条目并进入二级预览（Backspace 返回压缩包）",
                            ));
                            self.load_file(f, true, true, cx);
                        } else if let Some(dir) = output_dir {
                            self.push_toast(i18n::tr_zh_fmt_str(
                                "已解压至：{{dir}}",
                                &[("dir", dir.as_str())],
                            ));
                            call_rpc_fire_and_forget(
                                "quicklook",
                                "quicklook.showInFolder",
                                json!({ "path": dir }),
                            );
                        }
                    } else {
                        let err_s = error.unwrap_or_else(|| i18n::tr_zh_str("未知错误"));
                        self.push_toast(i18n::tr_zh_fmt_str(
                            "解压失败：{{error}}",
                            &[("error", err_s.as_str())],
                        ));
                    }
                    changed = true;
                }
                AsyncQlMsg::Notice(msg) => {
                    self.push_toast(msg);
                    changed = true;
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn apply_loaded_payload(&mut self, payload: QuickLookPayload, cx: &mut Context<Self>) {
        let seq = self.load_seq;
        self.loading = false;
        self.payload = payload;

        // 1. 按媒体比例自动贴合窗口尺寸（不抢用户手动缩放态）
        if !self.user_resized_in_session {
            let is_fb = self.payload.office_fallback
                || self.payload.design_fallback
                || self.payload.file_type == "binary";
            self.fit_window_async(
                &self.payload.file_type.clone(),
                self.payload.image_width,
                self.payload.image_height,
                is_fb,
                true,
                cx,
            );
        }

        // 2. 分类型准备渲染资产
        match self.payload.file_type.as_str() {
            "image" | "psd" | "cdr" | "vector_design" | "cad_snapshot" => {
                self.spawn_image_decode_task(seq);
            }
            "code" | "html" => {
                self.code_lines = self.payload.content.lines().map(String::from).collect();
                self.recompute_find_matches();
            }
            "markdown" | "document" => {
                self.code_lines = self.payload.content.lines().map(String::from).collect();
                self.md_blocks = parse_markdown_blocks(&self.payload.content);
                self.embed_image_cache.clear();
                for (i, uri) in self.payload.embedded_images.iter().enumerate() {
                    if let Some(arc) = decode_data_uri_to_gpui_image(uri) {
                        self.embed_image_cache.insert(i, arc);
                    }
                }
                self.recompute_find_matches();
            }
            "csv" => {
                self.code_lines = self.payload.content.lines().map(String::from).collect();
                let (rows, trunc) = parse_csv_table(&self.payload.content, &self.payload.csv_delimiter, 1000, 48);
                self.csv_sheet = Some(SpreadsheetSheet {
                    name: self.payload.name.clone(),
                    rows,
                    truncated_rows: trunc,
                    truncated_cols: false,
                });
            }
            "pdf" => {
                self.pdf_page_cache.clear();
                for (idx, uri) in self.payload.pdf_pages.iter().enumerate() {
                    if let Some(arc) = decode_data_uri_to_gpui_image(uri) {
                        self.pdf_page_cache.insert(idx as u32, arc);
                    }
                }
                if self.pdf_page_cache.is_empty() && !self.payload.pdf_password_protected {
                    self.request_pdf_page(0, cx);
                }
            }
            "audio" => {
                if self.audio_player.open(&self.payload.path) {
                    self.audio_dur_ms = self.audio_player.duration_ms();
                    let _ = self.audio_player.play();
                    self.audio_playing = self.audio_player.is_playing();
                    self.sync_state_to_cpp();
                }
            }
            "video" => {
                if !self.payload.poster_data_uri.is_empty() {
                    self.video_poster_image = decode_data_uri_to_gpui_image(&self.payload.poster_data_uri);
                }
                // 所有视频均异步调用 FFmpeg 5 帧探针以获得关键帧胶片条与完整编码参数
                if is_ipc_connected() {
                    self.video_probing = true;
                    let tx = self.async_tx.clone();
                    let path = self.payload.path.clone();
                    call_rpc(
                        "quicklook",
                        "quicklook.probeVideo",
                        json!({ "path": path }),
                        move |val| {
                            let probe = QuickLookPayload::parse_video_probe(&val);
                            let mut frames = HashMap::new();
                            for (i, f) in probe.frames.iter().enumerate() {
                                if let Some(arc) = decode_data_uri_to_gpui_image(&f.data_uri) {
                                    frames.insert(i, arc);
                                }
                            }
                            let _ = tx.send(AsyncQlMsg::VideoProbeReady { seq, probe, frames });
                        },
                    );
                }
            }
            _ => {}
        }
    }

    fn spawn_image_decode_task(&self, seq: u64) {
        let path = self.payload.path.clone();
        let data_uri = if !self.payload.image_pages.is_empty() {
            self.payload
                .image_pages
                .get(self.image_page_idx)
                .cloned()
                .unwrap_or_else(|| self.payload.data_uri.clone())
        } else {
            self.payload.data_uri.clone()
        };
        let rot = self.image_rotate_deg;
        let fh = self.image_flip_h;
        let fv = self.image_flip_v;
        let tx = self.async_tx.clone();
        std::thread::spawn(move || {
            let frame = load_and_transform_image_bg(&path, &data_uri, rot, fh, fv);
            let _ = tx.send(AsyncQlMsg::ImageReady { seq, frame });
        });
    }

    fn request_pdf_page(&mut self, page_idx: u32, cx: &mut Context<Self>) {
        if self.pdf_page_cache.contains_key(&page_idx) || self.pdf_loading_pages.contains(&page_idx) {
            return;
        }
        if !is_ipc_connected() {
            return;
        }
        self.pdf_loading_pages.insert(page_idx);
        let seq = self.load_seq;
        let path = self.payload.path.clone();
        let width_px = ((1360.0 * self.pdf_zoom.clamp(1.0, 1.8)).round() as u32).clamp(1200, 2400);
        let tx = self.async_tx.clone();
        call_rpc(
            "quicklook",
            "quicklook.renderPdfPage",
            json!({ "path": path, "pageIndex": page_idx, "targetWidthPx": width_px }),
            move |val| {
                let total = val.get("totalPageCount").and_then(Value::as_u64).unwrap_or(0) as u32;
                let decoded_img = val
                    .get("pageDataUri")
                    .and_then(Value::as_str)
                    .and_then(decode_data_uri_to_gpui_image);
                let _ = tx.send(AsyncQlMsg::PdfPageReady {
                    seq,
                    page_idx,
                    image: decoded_img,
                    total_pages: total,
                });
            },
        );
        cx.notify();
    }

    fn go_pdf_page(&mut self, page_idx: u32, cx: &mut Context<Self>) {
        let max_idx = self.payload.pdf_page_count.max(1).saturating_sub(1);
        let clamped = page_idx.min(max_idx);
        self.pdf_active_page = clamped;
        reset_scroll_handle(&self.content_scroll);
        self.prune_pdf_page_cache();
        self.request_pdf_page(clamped, cx);
        // 静默预加载下一页，翻页零等待！
        if clamped + 1 <= max_idx {
            self.request_pdf_page(clamped + 1, cx);
        }
        cx.notify();
    }

    /// 维持 PDF 渲染页 ±2（共 5 页）滑窗，避免长文档翻阅时位图缓存无限上涨
    fn prune_pdf_page_cache(&mut self) {
        let active = self.pdf_active_page;
        self.pdf_page_cache
            .retain(|&page, _| should_keep_pdf_cached_page(page, active));
    }

    fn desired_poll_interval(&self) -> Duration {
        let has_active_work = self.loading
            || self.video_probing
            || self.archive_extracting
            || self.audio_playing
            || !self.pdf_loading_pages.is_empty()
            || self.toast_notice.is_some();
        compute_quicklook_poll_interval(self.visible, has_active_work)
    }

    /// L0 温释放/显式修剪：立即释放高内存占用位图、PDF 页缓存、视频帧与长文本载荷（保留轻窗口壳以便极速复开）
    pub fn release_heavy_caches(&mut self, cx: &mut Context<Self>) {
        self.loaded_image = None;
        self.pdf_page_cache.clear();
        self.pdf_page_cache.shrink_to_fit();
        self.pdf_loading_pages.clear();
        self.embed_image_cache.clear();
        self.embed_image_cache.shrink_to_fit();
        self.video_frame_images.clear();
        self.video_frame_images.shrink_to_fit();
        self.video_poster_image = None;
        self.video_probe = None;
        if !self.visible {
            self.code_lines.clear();
            self.code_lines.shrink_to_fit();
            self.md_blocks.clear();
            self.md_blocks.shrink_to_fit();
            self.csv_sheet = None;
            self.payload.content.clear();
            self.payload.content.shrink_to_fit();
            self.payload.data_uri.clear();
            self.payload.data_uri.shrink_to_fit();
            self.payload.poster_data_uri.clear();
            self.payload.poster_data_uri.shrink_to_fit();
            self.payload.image_pages.clear();
            self.payload.image_pages.shrink_to_fit();
            self.payload.pdf_pages.clear();
            self.payload.pdf_pages.shrink_to_fit();
            self.payload.embedded_images.clear();
            self.payload.embedded_images.shrink_to_fit();
        }
        self.heavy_cache_released = true;
        cx.notify();
    }

    fn fit_window_async(
        &self,
        file_type: &str,
        content_w: u32,
        content_h: u32,
        is_fallback: bool,
        keep_center: bool,
        cx: &mut Context<Self>,
    ) {
        let ft = file_type.to_string();
        cx.spawn(async move |_, _| {
            let (tw, th) = compute_quicklook_window_size_dip(
                &ft,
                content_w,
                content_h,
                is_fallback,
                1680.0,
                920.0,
            );
            let _ = fit_quicklook_window_on_cursor_monitor(QUICKLOOK_WINDOW_TITLE, tw, th, keep_center);
        })
        .detach();
    }

    fn poll_periodic_tasks(&mut self, cx: &mut Context<Self>) {
        let mut notify = false;

        // 1. Toast 到期清理
        if let Some((_, at)) = self.toast_notice {
            if at.elapsed() >= Duration::from_millis(2200) {
                self.toast_notice = None;
                notify = true;
            }
        }

        // 2. 音频播放进度条实时刷新
        if self.payload.file_type == "audio" && self.audio_player.is_opened() {
            let playing = self.audio_player.is_playing();
            let pos = self.audio_player.position_ms();
            if playing != self.audio_playing || pos != self.audio_pos_ms {
                let prev_playing = self.audio_playing;
                self.audio_playing = playing;
                self.audio_pos_ms = pos;
                if prev_playing != playing {
                    self.sync_state_to_cpp();
                }
                notify = true;
            }
        }

        // 3. 失焦自动关闭守护（带 400ms 打开宽限期 + 图钉豁免 + 搜索窗豁免 + 原生 Office COM 豁免）
        if self.visible
            && !self.pinned
            && !self.office_native_mode
            && self.shown_at.elapsed() >= Duration::from_millis(450)
            && should_auto_dismiss_quicklook(QUICKLOOK_WINDOW_TITLE, SEARCH_WINDOW_TITLE_REF)
        {
            self.hide_self(cx);
            return;
        }

        // 3.5 隐藏满 10 秒自动温卸载重图/PDF/视频帧载荷（保留轻窗口壳供连按空格瞬开，由 memory_governor 45s/120s 回收窗口）
        if !self.visible && !self.heavy_cache_released {
            if let Some(since) = self.hidden_at {
                if since.elapsed() >= Duration::from_secs(QUICKLOOK_HIDE_HEAVY_RELEASE_SECS) {
                    self.release_heavy_caches(cx);
                    return;
                }
            }
        }

        if notify {
            cx.notify();
        }
    }

    fn sync_state_to_cpp(&self) {
        if !is_ipc_connected() {
            return;
        }
        let hwnd = find_own_window_hwnd_u64(QUICKLOOK_WINDOW_TITLE);
        call_rpc_fire_and_forget(
            "quicklook",
            "quicklook.stateSync",
            json!({
                "visible": self.visible,
                "pinned": self.pinned,
                "mediaPlaying": self.audio_playing,
                "hwnd": hwnd,
                "path": self.current_path
            }),
        );
    }

    fn push_toast(&mut self, msg: impl Into<String>) {
        self.toast_notice = Some((msg.into(), Instant::now()));
    }

    fn on_find_query_changed(&mut self, q: String, cx: &mut Context<Self>) {
        self.find_query = q;
        self.recompute_find_matches();
        self.scroll_to_active_find_match();
        cx.notify();
    }

    fn recompute_find_matches(&mut self) {
        self.find_matches = find_matching_line_indices(&self.code_lines, &self.find_query);
        self.find_active_idx = 0;
    }

    fn is_code_editor_active(&self) -> bool {
        match self.payload.file_type.as_str() {
            "code" => true,
            "html" => !self.html_text_mode,
            "markdown" => self.markdown_source_mode,
            "csv" => self.csv_source_mode || self.csv_sheet.is_none(),
            _ => false,
        }
    }

    fn is_tall_image_scroll_active(&self) -> bool {
        self.is_image_like()
            && self.tall_image_scroll_mode
            && self
                .loaded_image
                .as_ref()
                .map(|f| is_tall_scroll_image(f.width, f.height))
                .unwrap_or(false)
    }

    fn is_vertically_scrollable_view(&self) -> bool {
        if self.is_tall_image_scroll_active() {
            return true;
        }
        matches!(
            self.payload.file_type.as_str(),
            "code"
                | "markdown"
                | "document"
                | "html"
                | "csv"
                | "spreadsheet"
                | "presentation"
                | "pdf"
                | "folder"
                | "archive"
                | "font"
                | "video"
                | "binary"
        )
    }

    fn scroll_to_active_find_match(&self) {
        if !self.is_code_editor_active() {
            return;
        }
        let Some(&line_idx) = self.find_matches.get(self.find_active_idx) else {
            return;
        };
        let max_y: f32 = self.content_scroll.max_offset().y.into();
        if max_y <= 0.5 {
            return;
        }
        let vp_h: f32 = self.content_scroll.bounds().size.height.into();
        let line_h = (self.code_font_size * 1.56).max(20.0);
        let target_y = compute_find_match_scroll_offset_y(line_idx, line_h, 8.0, vp_h, max_y);
        let cur_x = self.content_scroll.offset().x;
        self.content_scroll.set_offset(point(cur_x, px(target_y)));
    }

    fn open_default_and_hide(&mut self, cx: &mut Context<Self>) {
        if self.current_path.is_empty() {
            return;
        }
        call_rpc_fire_and_forget("quicklook", "quicklook.open", json!({ "path": self.current_path }));
        self.hide_self(cx);
    }

    fn show_in_folder_and_hide(&mut self, cx: &mut Context<Self>) {
        if self.current_path.is_empty() {
            return;
        }
        call_rpc_fire_and_forget(
            "quicklook",
            "quicklook.showInFolder",
            json!({ "path": self.current_path }),
        );
        self.hide_self(cx);
    }

    fn open_with_dialog(&mut self, cx: &mut Context<Self>) {
        if self.current_path.is_empty() {
            return;
        }
        call_rpc_fire_and_forget(
            "quicklook",
            "quicklook.openWith",
            json!({ "path": self.current_path }),
        );
        self.push_toast(i18n::tr_zh_str("正在呼出系统「打开方式」对话框…"));
        cx.notify();
    }

    fn copy_path(&mut self, cx: &mut Context<Self>) {
        if self.current_path.is_empty() {
            return;
        }
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(self.current_path.clone()));
        self.push_toast(i18n::tr_zh_str("已复制文件完整路径"));
        cx.notify();
    }

    fn copy_image(&mut self, cx: &mut Context<Self>) {
        let tx = self.async_tx.clone();
        call_rpc(
            "quicklook",
            "quicklook.copyImage",
            json!({ "path": self.current_path, "dataUri": self.payload.data_uri }),
            move |val| {
                let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                let _ = tx.send(AsyncQlMsg::Notice(if ok {
                    i18n::tr_zh_str("已复制图片到剪贴板（可直接 Ctrl+V 粘贴）")
                } else {
                    i18n::tr_zh_str("图片复制失败")
                }));
            },
        );
        cx.notify();
    }

    fn pin_image_to_desktop(&mut self, cx: &mut Context<Self>) {
        let tx = self.async_tx.clone();
        call_rpc(
            "quicklook",
            "capture.pinImageFile",
            json!({ "path": self.current_path }),
            move |val| {
                let ok = val.is_object() && val.get("error").is_none();
                let _ = tx.send(AsyncQlMsg::Notice(if ok {
                    i18n::tr_zh_str("已生成桌面置顶贴图")
                } else {
                    i18n::tr_zh_str("桌面贴图失败")
                }));
            },
        );
        cx.notify();
    }

    fn ocr_current_image(&mut self, cx: &mut Context<Self>) {
        let tx = self.async_tx.clone();
        self.push_toast(i18n::tr_zh_str("正在调用离线 OCR 引擎识别图片文字…"));
        call_rpc(
            "quicklook",
            "quicklook.ocrImage",
            json!({ "path": self.current_path }),
            move |val| {
                let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                if !ok {
                    let _ = tx.send(AsyncQlMsg::Notice(i18n::tr_zh_str(
                        "OCR 识图未返回文本或插件未就绪",
                    )));
                }
            },
        );
        cx.notify();
    }

    fn toggle_window_pin(&mut self, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        let next = self.pinned;
        self.sync_state_to_cpp();
        cx.spawn(async move |_, _| {
            let _ = set_own_window_topmost(QUICKLOOK_WINDOW_TITLE, next);
        })
        .detach();
        self.push_toast(if next {
            i18n::tr_zh_str("已置顶锁定（失焦不自动关闭）")
        } else {
            i18n::tr_zh_str("已取消置顶锁定")
        });
        cx.notify();
    }

    fn toggle_window_max(&mut self, cx: &mut Context<Self>) {
        let _ = toggle_own_window_maximized(QUICKLOOK_WINDOW_TITLE);
        cx.notify();
    }

    fn toggle_office_native_mode(&mut self, cx: &mut Context<Self>) {
        self.office_native_mode = !self.office_native_mode;
        let enabled = self.office_native_mode;
        let hwnd = find_own_window_hwnd_u64(QUICKLOOK_WINDOW_TITLE);
        call_rpc_fire_and_forget(
            "quicklook",
            "quicklook.setOfficeViewModeForHwnd",
            json!({ "native": enabled, "hwnd": hwnd, "path": self.current_path }),
        );
        self.push_toast(if enabled {
            i18n::tr_zh_str("已切换至本机 Office/WPS 隔离原生渲染视图")
        } else {
            i18n::tr_zh_str("已切回 Tools3000 零依赖极速预览视图")
        });
        cx.notify();
    }

    fn open_file_locksmith(&mut self, cx: &mut Context<Self>) {
        call_rpc_fire_and_forget(
            "quicklook",
            "system.openFileLocksmith",
            json!({ "path": self.current_path }),
        );
        self.push_toast(i18n::tr_zh_str("正在拉起文件占用解锁诊断窗口…"));
        cx.notify();
    }

    fn trigger_archive_extract(&mut self, entry_path: Option<String>, cx: &mut Context<Self>) {
        if self.archive_extracting {
            return;
        }
        self.archive_extracting = true;
        let tx = self.async_tx.clone();
        call_rpc(
            "quicklook",
            "quicklook.extractArchive",
            json!({
                "path": self.current_path,
                "entryPath": entry_path.unwrap_or_default()
            }),
            move |v| {
                let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(false);
                let _ = tx.send(AsyncQlMsg::ArchiveExtracted {
                    ok,
                    extracted_file: v.get("extractedFile").and_then(Value::as_str).map(String::from),
                    output_dir: v.get("outputDir").and_then(Value::as_str).map(String::from),
                    error: v.get("error").and_then(Value::as_str).map(String::from),
                });
            },
        );
        cx.notify();
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let key = ks.key.as_str();
        let ctrl = ks.modifiers.control;
        let alt = ks.modifiers.alt;
        let shift = ks.modifiers.shift;
        let find_focused = self.find_input.read(cx).focus_handle(cx).is_focused(window);

        // 1. Esc 分级退出：先关页内搜索框，再隐藏 QuickLook
        if key == "escape" && !ctrl && !alt && !shift {
            if self.find_bar_open {
                self.find_bar_open = false;
                self.find_query.clear();
                self.find_matches.clear();
                window.focus(&self.focus_handle, cx);
                cx.notify();
            } else {
                self.hide_self(cx);
            }
            cx.stop_propagation();
            return;
        }

        // 2. Ctrl+F 打开/聚焦页内搜索栏
        if ctrl && !alt && key.eq_ignore_ascii_case("f") {
            if matches!(
                self.payload.file_type.as_str(),
                "code" | "markdown" | "document" | "html" | "csv" | "spreadsheet" | "folder" | "archive"
            ) {
                self.find_bar_open = true;
                self.find_input.update(cx, |inp, cx| inp.focus(window, cx));
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }

        // 页内搜索框获焦时仅处理 Enter / Shift+Enter 跳转，其余按键留给输入框打字
        if find_focused {
            if key == "enter" && !self.find_matches.is_empty() {
                if shift {
                    self.find_active_idx = if self.find_active_idx == 0 {
                        self.find_matches.len() - 1
                    } else {
                        self.find_active_idx - 1
                    };
                } else {
                    self.find_active_idx = (self.find_active_idx + 1) % self.find_matches.len();
                }
                self.scroll_to_active_find_match();
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }

        // 3. Space：音频模式下切换播放/暂停，其余关闭 QuickLook
        if key == "space" && !ctrl && !alt && !shift {
            if self.payload.file_type == "audio" && self.audio_player.is_opened() {
                self.audio_playing = self.audio_player.toggle();
                self.sync_state_to_cpp();
                cx.notify();
            } else {
                self.hide_self(cx);
            }
            cx.stop_propagation();
            return;
        }

        // 4. Enter / Ctrl+Enter
        if key == "enter" && !alt {
            if ctrl {
                self.show_in_folder_and_hide(cx);
            } else {
                self.open_default_and_hide(cx);
            }
            cx.stop_propagation();
            return;
        }

        // 5. F11 最大化
        if key == "f11" {
            self.toggle_window_max(cx);
            cx.stop_propagation();
            return;
        }

        // 6. Backspace 返回上级目录/压缩包
        if key == "backspace" && !ctrl && !alt {
            if let Some(prev) = self.nav_stack.pop() {
                self.load_file(prev, true, false, cx);
                cx.stop_propagation();
            }
            return;
        }

        // 7. Ctrl+C：图片复制像素，其他复制路径
        if ctrl && !alt && !shift && key.eq_ignore_ascii_case("c") {
            if self.is_image_like() {
                self.copy_image(cx);
            } else {
                self.copy_path(cx);
            }
            cx.stop_propagation();
            return;
        }

        // 8. Alt/Ctrl + Up/Down 强制切换上一个/下一个文件
        if (alt || ctrl) && (key == "up" || key == "down") {
            self.step_sibling(if key == "up" { -1 } else { 1 }, cx);
            cx.stop_propagation();
            return;
        }

        // 9. 格式专属快捷键与统一键盘阅读滚动
        let ft = self.payload.file_type.as_str();
        match key {
            "home" if !ctrl && !alt => {
                if ft == "pdf" {
                    self.go_pdf_page(0, cx);
                    cx.stop_propagation();
                } else if ft == "presentation" {
                    if self.active_slide_idx != 0 {
                        self.active_slide_idx = 0;
                        reset_scroll_handle(&self.content_scroll);
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if self.is_vertically_scrollable_view() {
                    if apply_keyboard_scroll(&self.content_scroll, ScrollNavCommand::Home) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
            }
            "end" if !ctrl && !alt => {
                if ft == "pdf" {
                    let last = self.payload.pdf_page_count.max(1).saturating_sub(1);
                    self.go_pdf_page(last, cx);
                    cx.stop_propagation();
                } else if ft == "presentation" {
                    if let Some(ref p) = self.payload.presentation {
                        if !p.slides.is_empty() {
                            self.active_slide_idx = p.slides.len() - 1;
                            reset_scroll_handle(&self.content_scroll);
                            cx.notify();
                        }
                    }
                    cx.stop_propagation();
                } else if self.is_vertically_scrollable_view() {
                    if apply_keyboard_scroll(&self.content_scroll, ScrollNavCommand::End) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
            }
            "pageup" if !ctrl && !alt => {
                if ft == "pdf" {
                    let cur = self.pdf_active_page;
                    if cur > 0 {
                        self.go_pdf_page(cur - 1, cx);
                    }
                    cx.stop_propagation();
                } else if ft == "presentation" {
                    if self.active_slide_idx > 0 {
                        self.active_slide_idx -= 1;
                        reset_scroll_handle(&self.content_scroll);
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if self.is_vertically_scrollable_view() {
                    if apply_keyboard_scroll(&self.content_scroll, ScrollNavCommand::PageUp) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if self.is_image_like() {
                    self.step_sibling(-1, cx);
                    cx.stop_propagation();
                }
            }
            "pagedown" if !ctrl && !alt => {
                if ft == "pdf" {
                    self.go_pdf_page(self.pdf_active_page + 1, cx);
                    cx.stop_propagation();
                } else if ft == "presentation" {
                    if let Some(ref p) = self.payload.presentation {
                        if self.active_slide_idx + 1 < p.slides.len() {
                            self.active_slide_idx += 1;
                            reset_scroll_handle(&self.content_scroll);
                            cx.notify();
                        }
                    }
                    cx.stop_propagation();
                } else if self.is_vertically_scrollable_view() {
                    if apply_keyboard_scroll(&self.content_scroll, ScrollNavCommand::PageDown) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if self.is_image_like() {
                    self.step_sibling(1, cx);
                    cx.stop_propagation();
                }
            }
            "left" => {
                if ft == "pdf" {
                    let cur = self.pdf_active_page;
                    if cur > 0 {
                        self.go_pdf_page(cur - 1, cx);
                    }
                    cx.stop_propagation();
                } else if ft == "presentation" {
                    if self.active_slide_idx > 0 {
                        self.active_slide_idx -= 1;
                        reset_scroll_handle(&self.content_scroll);
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if !ctrl && !alt && apply_keyboard_scroll(&self.content_scroll, ScrollNavCommand::StepLeft) {
                    cx.notify();
                    cx.stop_propagation();
                } else if (self.is_image_like() && (self.image_scale <= 1.02 || self.is_tall_image_scroll_active() || alt || ctrl))
                    || !matches!(ft, "cad_dxf" | "model_3d")
                {
                    self.step_sibling(-1, cx);
                    cx.stop_propagation();
                }
            }
            "right" => {
                if ft == "pdf" {
                    self.go_pdf_page(self.pdf_active_page + 1, cx);
                    cx.stop_propagation();
                } else if ft == "presentation" {
                    if let Some(ref p) = self.payload.presentation {
                        if self.active_slide_idx + 1 < p.slides.len() {
                            self.active_slide_idx += 1;
                            reset_scroll_handle(&self.content_scroll);
                            cx.notify();
                        }
                    }
                    cx.stop_propagation();
                } else if !ctrl && !alt && apply_keyboard_scroll(&self.content_scroll, ScrollNavCommand::StepRight) {
                    cx.notify();
                    cx.stop_propagation();
                } else if (self.is_image_like() && (self.image_scale <= 1.02 || self.is_tall_image_scroll_active() || alt || ctrl))
                    || !matches!(ft, "cad_dxf" | "model_3d")
                {
                    self.step_sibling(1, cx);
                    cx.stop_propagation();
                }
            }
            "up" | "down" if !ctrl && !alt => {
                let cmd = if key == "up" {
                    ScrollNavCommand::StepUp
                } else {
                    ScrollNavCommand::StepDown
                };
                if self.is_vertically_scrollable_view()
                    && apply_keyboard_scroll(&self.content_scroll, cmd)
                {
                    cx.notify();
                    cx.stop_propagation();
                } else if (!self.is_tall_image_scroll_active() && self.is_image_like())
                    || matches!(ft, "audio" | "video" | "binary" | "cad_dxf" | "model_3d")
                {
                    self.step_sibling(if key == "up" { -1 } else { 1 }, cx);
                    cx.stop_propagation();
                }
            }
            "=" | "+" => {
                if self.is_image_like() {
                    self.image_scale = (self.image_scale + 0.25).clamp(0.1, 8.0);
                    cx.notify();
                    cx.stop_propagation();
                } else if ft == "pdf" {
                    self.pdf_zoom = (self.pdf_zoom + 0.2).clamp(0.5, 2.5);
                    cx.notify();
                    cx.stop_propagation();
                } else if ctrl && matches!(ft, "code" | "markdown" | "document" | "html") {
                    self.code_font_size = (self.code_font_size + 1.0).clamp(12.0, 24.0);
                    cx.notify();
                    cx.stop_propagation();
                }
            }
            "-" => {
                if self.is_image_like() {
                    self.image_scale = (self.image_scale - 0.25).clamp(0.1, 8.0);
                    cx.notify();
                    cx.stop_propagation();
                } else if ft == "pdf" {
                    self.pdf_zoom = (self.pdf_zoom - 0.2).clamp(0.5, 2.5);
                    cx.notify();
                    cx.stop_propagation();
                } else if ctrl && matches!(ft, "code" | "markdown" | "document" | "html") {
                    self.code_font_size = (self.code_font_size - 1.0).clamp(12.0, 24.0);
                    cx.notify();
                    cx.stop_propagation();
                }
            }
            "0" => {
                if self.is_image_like() {
                    self.image_scale = 1.0;
                    self.image_pan_x = 0.0;
                    self.image_pan_y = 0.0;
                    cx.notify();
                    cx.stop_propagation();
                } else if ft == "pdf" {
                    self.pdf_zoom = 1.0;
                    cx.notify();
                    cx.stop_propagation();
                } else if ctrl {
                    self.code_font_size = 13.0;
                    cx.notify();
                    cx.stop_propagation();
                }
            }
            "1" if !ctrl && !alt && self.is_image_like() => {
                self.image_scale = if (self.image_scale - 1.0).abs() < 0.05 { 2.0 } else { 1.0 };
                self.image_pan_x = 0.0;
                self.image_pan_y = 0.0;
                cx.notify();
                cx.stop_propagation();
            }
            k if k.eq_ignore_ascii_case("r") && !ctrl && !alt && self.is_image_like() => {
                self.image_rotate_deg = if shift {
                    (self.image_rotate_deg + 270) % 360
                } else {
                    (self.image_rotate_deg + 90) % 360
                };
                self.spawn_image_decode_task(self.load_seq);
                cx.notify();
                cx.stop_propagation();
            }
            k if k.eq_ignore_ascii_case("h") && !ctrl && !alt && self.is_image_like() => {
                self.image_flip_h = !self.image_flip_h;
                self.spawn_image_decode_task(self.load_seq);
                cx.notify();
                cx.stop_propagation();
            }
            k if k.eq_ignore_ascii_case("v") && !ctrl && !alt && self.is_image_like() => {
                self.image_flip_v = !self.image_flip_v;
                self.spawn_image_decode_task(self.load_seq);
                cx.notify();
                cx.stop_propagation();
            }
            k if k.eq_ignore_ascii_case("t") && !ctrl && !alt && self.is_image_like() => {
                self.image_bg_mode = self.image_bg_mode.next();
                cx.notify();
                cx.stop_propagation();
            }
            k if (k.eq_ignore_ascii_case("w") && !ctrl && !alt)
                || (alt && k.eq_ignore_ascii_case("z")) =>
            {
                if matches!(ft, "code" | "html" | "markdown" | "csv") {
                    self.word_wrap = !self.word_wrap;
                    cx.notify();
                    cx.stop_propagation();
                }
            }
            k if k.eq_ignore_ascii_case("l") && !ctrl && !alt => {
                if matches!(ft, "code" | "html" | "markdown" | "csv") {
                    self.show_line_numbers = !self.show_line_numbers;
                    cx.notify();
                    cx.stop_propagation();
                }
            }
            k if k.eq_ignore_ascii_case("m") && !ctrl && !alt => {
                match ft {
                    "markdown" => self.markdown_source_mode = !self.markdown_source_mode,
                    "csv" => self.csv_source_mode = !self.csv_source_mode,
                    "html" => self.html_text_mode = !self.html_text_mode,
                    "binary" => self.show_hex_dump = !self.show_hex_dump,
                    _ => return,
                }
                cx.notify();
                cx.stop_propagation();
            }
            k if k.eq_ignore_ascii_case("p") && !ctrl && !alt => {
                if self.is_image_like() {
                    self.pin_image_to_desktop(cx);
                } else {
                    self.toggle_window_pin(cx);
                }
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn is_image_like(&self) -> bool {
        matches!(
            self.payload.file_type.as_str(),
            "image" | "psd" | "cdr" | "vector_design" | "cad_snapshot"
        )
    }

    fn render_code_editor_view(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = CodeLang::from_ext(&self.payload.extension);
        let active_match_line = self.find_matches.get(self.find_active_idx).copied();
        let line_count = self.code_lines.len();
        let render_limit = line_count.min(1800);
        let gutter_w = if line_count >= 10000 {
            62.0
        } else if line_count >= 1000 {
            52.0
        } else {
            44.0
        };
        let font_sz = self.code_font_size;
        let line_h = (font_sz * 1.56).max(20.0);

        ql_scroll_frame(
            "ql-code-scrollbar",
            &self.content_scroll,
            if self.word_wrap {
                ScrollbarAxis::Vertical
            } else {
                ScrollbarAxis::Both
            },
            pal,
            v_flex()
                .id("ql-code-scroll")
                .size_full()
                .overflow_scroll()
                .track_scroll(&self.content_scroll)
                .bg(pal.surface_bg)
                .py(px(8.0))
                .pb(px(16.0))
                .pr(px(12.0))
                .children((0..render_limit).map(|i| {
                let ln = &self.code_lines[i];
                let is_active = active_match_line == Some(i);
                let row_bg = if is_active {
                    hex_alpha(0xF59E0B, if pal.dark { 0x24 } else { 0x1D })
                } else {
                    gpui_kit::transparent_black()
                };
                h_flex()
                    .w_full()
                    .min_h(px(line_h))
                    .px(px(10.0))
                    .gap(px(12.0))
                    .items_start()
                    .bg(row_bg)
                    .when(self.show_line_numbers, |r| {
                        r.child(
                            div()
                                .w(px(gutter_w))
                                .flex_shrink_0()
                                .text_right()
                                .font_family(cached_mono_font_family())
                                .text_size(crate::typography::fpx((font_sz - 1.0).max(12.0)))
                                .line_height(crate::typography::spx(line_h))
                                .text_color(pal.text_muted)
                                .child(format!("{}", i + 1)),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .when(!self.word_wrap, |d| d.whitespace_nowrap())
                            .font_family(cached_mono_font_family())
                            .text_size(crate::typography::fpx(font_sz))
                            .line_height(crate::typography::spx(line_h))
                            .child(build_highlighted_code_line(
                                ln,
                                lang,
                                &self.find_query,
                                is_active,
                                pal,
                            )),
                    )
            }))
            .when(line_count > render_limit || self.payload.truncated, |col| {
                let rendered_s = render_limit.to_string();
                let total_s = line_count.to_string();
                col.child(
                    h_dir()
                        .m(px(12.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .gap(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_secondary)
                                .child(if self.payload.truncated {
                                    i18n::tr_zh(
                                        "大文件预览已保护性截断，可按需加载更大片段或按 Enter 打开完整文件",
                                    )
                                } else {
                                    i18n::tr_zh_fmt(
                                        "已渲染前 {{rendered}} / {{total}} 行（支持 Ctrl+F 全文搜索）",
                                        &[
                                            ("rendered", rendered_s.as_str()),
                                            ("total", total_s.as_str()),
                                        ],
                                    )
                                }),
                        )
                        .when(self.payload.truncated && is_ipc_connected(), |r| {
                            r.child(
                                h_dir()
                                    .id("ql-code-load-more")
                                    .flex_shrink_0()
                                    .h(px(25.0))
                                    .px(px(10.0))
                                    .rounded(px(R_CHIP))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .on_click(cx.listener(|this, _, _, cx| this.reload_large_text(cx)))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .whitespace_nowrap()
                                            .child(i18n::tr_zh("加载更多至 2 MB")),
                                    ),
                            )
                        }),
                )
                }),
        )
    }

    fn render_dxf_full_view(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(dxf) = self.payload.dxf_data.clone() else {
            return div().size_full().into_any_element();
        };
        let rtl = is_rtl();
        let state = self.dxf_state.clone();
        let zoom_pct = (state.zoom * 100.0).round() as i32;
        let total_ents = dxf.total_entities;
        let layers_list = dxf.layers.clone();
        let layers_cnt = layers_list.len().to_string();
        let total_ents_s = total_ents.to_string();
        let show_layers = state.show_layers;
        let light_paper = state.light_paper;
        let hidden_layers = state.hidden_layers.clone();

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(build_dxf_canvas_view(
                dxf,
                state,
                cx.listener(|this, ev: &ScrollEvent, _, cx| {
                    let dy = ev.delta.pixel_delta(px(24.0)).y;
                    let factor = if dy > px(0.0) { 1.15 } else { 1.0 / 1.15 };
                    this.dxf_state.zoom = (this.dxf_state.zoom * factor).clamp(0.1, 50.0);
                    cx.notify();
                }),
                cx.listener(|this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        this.dxf_state.reset_fit();
                    } else {
                        this.dxf_state.dragging = true;
                        this.dxf_state.drag_start_x = ev.position.x.into();
                        this.dxf_state.drag_start_y = ev.position.y.into();
                        this.dxf_state.pan_start_x = this.dxf_state.pan_x;
                        this.dxf_state.pan_start_y = this.dxf_state.pan_y;
                    }
                    cx.notify();
                }),
                cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if this.dxf_state.dragging {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        this.dxf_state.pan_x = this.dxf_state.pan_start_x + (mx - this.dxf_state.drag_start_x);
                        this.dxf_state.pan_y = this.dxf_state.pan_start_y + (my - this.dxf_state.drag_start_y);
                        cx.notify();
                    }
                }),
                cx.listener(|this, _ev: &MouseUpEvent, _, _| {
                    this.dxf_state.dragging = false;
                }),
            ))
            // CAD 悬浮工具栏（起始角对齐）
            .child(
                h_dir()
                    .absolute()
                    .when(!rtl, |d| d.left(px(12.0)))
                    .when(rtl, |d| d.right(px(12.0)))
                    .top(px(12.0))
                    .p(px(5.0))
                    .gap(px(5.0))
                    .rounded(px(8.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .shadow_md()
                    .items_center()
                    .child(
                        div()
                            .px(px(6.0))
                            .font_family(cached_mono_font_family())
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(ltr_isolate(&format!("{zoom_pct}%"))),
                    )
                    .child(
                        h_dir()
                            .id("ql-dxf-fit")
                            .h(px(24.0))
                            .px(px(8.0))
                            .rounded(px(R_CHIP))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dxf_state.reset_fit();
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_primary)
                                    .whitespace_nowrap()
                                    .child(i18n::tr_zh("适应视图")),
                            ),
                    )
                    .child(
                        h_dir()
                            .id("ql-dxf-paper")
                            .h(px(24.0))
                            .px(px(8.0))
                            .rounded(px(R_CHIP))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dxf_state.light_paper = !this.dxf_state.light_paper;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_primary)
                                    .whitespace_nowrap()
                                    .child(if light_paper {
                                        i18n::tr_zh("经典黑底")
                                    } else {
                                        i18n::tr_zh("打印白底")
                                    }),
                            ),
                    )
                    .child(
                        h_dir()
                            .id("ql-dxf-layers-btn")
                            .h(px(24.0))
                            .px(px(8.0))
                            .gap(px(4.0))
                            .rounded(px(R_CHIP))
                            .items_center()
                            .cursor_pointer()
                            .bg(if show_layers { pal.accent_soft } else { gpui_kit::transparent_black() })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dxf_state.show_layers = !this.dxf_state.show_layers;
                                cx.notify();
                            }))
                            .child(lucide_svg("layers", 12.0).flex_shrink_0().text_color(pal.text_primary))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_primary)
                                    .whitespace_nowrap()
                                    .child(i18n::tr_zh_fmt(
                                        "图层 ({{count}})",
                                        &[("count", layers_cnt.as_str())],
                                    )),
                            ),
                    ),
            )
            // 图层可见性面板
            .when(show_layers, |root| {
                root.child(
                    div()
                        .absolute()
                        .when(!rtl, |d| d.left(px(12.0)))
                        .when(rtl, |d| d.right(px(12.0)))
                        .top(px(52.0))
                        .w(px(240.0))
                        .max_h(px(360.0))
                        .rounded(px(10.0))
                        .bg(pal.popover_bg)
                        .border_1()
                        .border_color(pal.overlay_border)
                        .shadow_lg()
                        .overflow_hidden()
                        .occlude()
                        .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            v_flex()
                                .id("ql-dxf-layers-panel")
                                .w_full()
                                .max_h(px(360.0))
                                .p(px(8.0))
                                .gap(px(4.0))
                                .overflow_y_scroll()
                                .track_scroll(&self.dxf_layers_scroll)
                                .children(layers_list.iter().enumerate().map(|(i, ly)| {
                            let hidden = hidden_layers.contains(&ly.name);
                            let name_toggle = ly.name.clone();
                            h_dir()
                                .id(SharedString::from(format!("ql-dxf-ly-{i}")))
                                .flex_shrink_0()
                                .w_full()
                                .h(px(26.0))
                                .px(px(7.0))
                                .gap(px(6.0))
                                .rounded(px(5.0))
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.dxf_state.hidden_layers.remove(&name_toggle) {
                                        this.dxf_state.hidden_layers.insert(name_toggle.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            lucide_svg(if hidden { "eye-off" } else { "eye" }, 12.0)
                                                .flex_shrink_0()
                                                .text_color(if hidden { pal.text_muted } else { pal.accent_text }),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(if hidden { pal.text_muted } else { pal.text_primary })
                                                .truncate()
                                                .child(ly.name.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(ltr_isolate(&format!("{}", ly.count))),
                                )
                                })),
                        )
                        .child(ql_overlay_scrollbar(
                            "ql-dxf-layers-scrollbar",
                            &self.dxf_layers_scroll,
                            ScrollbarAxis::Vertical,
                            pal,
                        )),
                )
            })
            // 实体数 HUD
            .child(
                div()
                    .absolute()
                    .when(!rtl, |d| d.right(px(12.0)))
                    .when(rtl, |d| d.left(px(12.0)))
                    .bottom(px(12.0))
                    .px(px(9.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .font_family(cached_mono_font_family())
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .text_color(pal.text_secondary)
                    .child(i18n::tr_zh_fmt(
                        "{{count}} 矢量实体 · 滚轮缩放 · 左键平移 · 双击适应",
                        &[("count", total_ents_s.as_str())],
                    )),
            )
            .into_any_element()
    }

    fn render_mesh_3d_full_view(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(mesh) = self.payload.mesh_data.clone() else {
            return div().size_full().into_any_element();
        };
        let rtl = is_rtl();
        let state = self.mesh_state.clone();
        let dims = mesh.dimensions;
        let tris = mesh.total_triangles;
        let tris_s = tris.to_string();
        let dims_iso = ltr_isolate(&format!("{:.1} × {:.1} × {:.1}", dims[0], dims[1], dims[2]));
        let wireframe = state.wireframe;
        let accent_hex = find_accent_spec(&self.accent).hex;

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(build_mesh_3d_canvas_view(
                mesh,
                state,
                self.dark,
                accent_hex,
                cx.listener(|this, ev: &ScrollEvent, _, cx| {
                    let dy = ev.delta.pixel_delta(px(24.0)).y;
                    let factor = if dy > px(0.0) { 1.12 } else { 1.0 / 1.12 };
                    this.mesh_state.zoom = (this.mesh_state.zoom * factor).clamp(0.25, 6.0);
                    cx.notify();
                }),
                cx.listener(|this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        this.mesh_state.reset_iso();
                    } else if ev.modifiers.shift {
                        this.mesh_state.dragging_pan = true;
                        this.mesh_state.drag_start_x = ev.position.x.into();
                        this.mesh_state.drag_start_y = ev.position.y.into();
                        this.mesh_state.pan_start_x = this.mesh_state.pan_x;
                        this.mesh_state.pan_start_y = this.mesh_state.pan_y;
                    } else {
                        this.mesh_state.dragging_orbit = true;
                        this.mesh_state.drag_start_x = ev.position.x.into();
                        this.mesh_state.drag_start_y = ev.position.y.into();
                        this.mesh_state.yaw_start = this.mesh_state.yaw;
                        this.mesh_state.pitch_start = this.mesh_state.pitch;
                    }
                    cx.notify();
                }),
                cx.listener(|this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                    this.mesh_state.dragging_pan = true;
                    this.mesh_state.drag_start_x = ev.position.x.into();
                    this.mesh_state.drag_start_y = ev.position.y.into();
                    this.mesh_state.pan_start_x = this.mesh_state.pan_x;
                    this.mesh_state.pan_start_y = this.mesh_state.pan_y;
                    cx.notify();
                }),
                cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    let mx: f32 = ev.position.x.into();
                    let my: f32 = ev.position.y.into();
                    if this.mesh_state.dragging_orbit {
                        this.mesh_state.yaw = this.mesh_state.yaw_start + (mx - this.mesh_state.drag_start_x) * 0.01;
                        this.mesh_state.pitch =
                            (this.mesh_state.pitch_start + (my - this.mesh_state.drag_start_y) * 0.01).clamp(-1.45, 1.45);
                        cx.notify();
                    } else if this.mesh_state.dragging_pan {
                        this.mesh_state.pan_x = this.mesh_state.pan_start_x + (mx - this.mesh_state.drag_start_x);
                        this.mesh_state.pan_y = this.mesh_state.pan_start_y + (my - this.mesh_state.drag_start_y);
                        cx.notify();
                    }
                }),
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.mesh_state.dragging_orbit = false;
                    this.mesh_state.dragging_pan = false;
                    cx.notify();
                }),
            ))
            .child(
                h_dir()
                    .absolute()
                    .when(!rtl, |d| d.left(px(12.0)))
                    .when(rtl, |d| d.right(px(12.0)))
                    .top(px(12.0))
                    .p(px(5.0))
                    .gap(px(5.0))
                    .rounded(px(8.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .shadow_md()
                    .child(
                        h_dir()
                            .id("ql-3d-wire")
                            .h(px(24.0))
                            .px(px(8.0))
                            .rounded(px(R_CHIP))
                            .items_center()
                            .cursor_pointer()
                            .bg(if wireframe { pal.accent_soft } else { gpui_kit::transparent_black() })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mesh_state.wireframe = !this.mesh_state.wireframe;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(if wireframe { pal.accent_text } else { pal.text_primary })
                                    .whitespace_nowrap()
                                    .child(if wireframe {
                                        i18n::tr_zh("实体 + 线框")
                                    } else {
                                        i18n::tr_zh("实体着色")
                                    }),
                            ),
                    )
                    .child(
                        h_dir()
                            .id("ql-3d-reset")
                            .h(px(24.0))
                            .px(px(8.0))
                            .rounded(px(R_CHIP))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mesh_state.reset_iso();
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_primary)
                                    .whitespace_nowrap()
                                    .child(i18n::tr_zh("重置等轴测")),
                            ),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .when(!rtl, |d| d.right(px(12.0)))
                    .when(rtl, |d| d.left(px(12.0)))
                    .top(px(12.0))
                    .px(px(9.0))
                    .py(px(4.5))
                    .rounded(px(6.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .font_family(cached_mono_font_family())
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .text_color(pal.text_secondary)
                    .child(i18n::tr_zh_fmt(
                        "{{tris}} 面 · {{dims}}",
                        &[("tris", tris_s.as_str()), ("dims", dims_iso.as_str())],
                    )),
            )
            .into_any_element()
    }

    fn render_main_stage(
        &self,
        stage_w: f32,
        stage_h: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if self.loading {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .child(lucide_svg("loader-circle", 26.0).text_color(pal.accent_text))
                .child(
                    div()
                        .text_center()
                        .px(px(16.0))
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(i18n::tr_zh("正在零阻塞解析文件内容…")),
                )
                .into_any_element();
        }

        if !self.payload.exists {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .px(px(18.0))
                .child(lucide_svg("file-warning", 32.0).text_color(pal.warning))
                .child(
                    div()
                        .text_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(i18n::tr_zh("文件不存在或暂无法访问")),
                )
                .child(
                    div()
                        .text_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .text_color(pal.text_muted)
                        .child(ltr_isolate(&self.current_path)),
                )
                .into_any_element();
        }

        if self.office_native_mode {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .px(px(18.0))
                .child(lucide_svg("app-window", 26.0).text_color(pal.accent_text))
                .child(
                    div()
                        .text_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(i18n::tr_zh("已切换至本机 Office/WPS 隔离原生预览宿主")),
                )
                .into_any_element();
        }

        match self.payload.file_type.as_str() {
            "image" | "psd" | "cdr" | "vector_design" | "cad_snapshot" => {
                if let Some(ref frame) = self.loaded_image {
                    if self.tall_image_scroll_mode && is_tall_scroll_image(frame.width, frame.height)
                    {
                        build_tall_image_scroll_view(
                            frame,
                            self.image_scale,
                            self.image_bg_mode,
                            stage_w,
                            &self.content_scroll,
                            pal,
                            cx.listener(|this, ev: &ScrollEvent, _, cx| {
                                if ev.modifiers.control {
                                    let dy = ev.delta.pixel_delta(px(24.0)).y;
                                    let factor = if dy > px(0.0) { 1.15 } else { 1.0 / 1.15 };
                                    this.image_scale = (this.image_scale * factor).clamp(0.25, 4.0);
                                    cx.notify();
                                    cx.stop_propagation();
                                }
                            }),
                        )
                        .into_any_element()
                    } else {
                        build_image_stage_view(
                            frame,
                            self.image_scale,
                            self.image_pan_x,
                            self.image_pan_y,
                            self.image_bg_mode,
                            stage_w,
                            stage_h,
                            pal,
                            cx.listener(|this, ev: &ScrollEvent, _, cx| {
                                let dy = ev.delta.pixel_delta(px(24.0)).y;
                                let factor = if dy > px(0.0) { 1.15 } else { 1.0 / 1.15 };
                                this.image_scale = (this.image_scale * factor).clamp(0.1, 8.0);
                                if this.image_scale <= 1.02 {
                                    this.image_pan_x = 0.0;
                                    this.image_pan_y = 0.0;
                                }
                                cx.notify();
                            }),
                            cx.listener(|this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                                let is_dbl = ev.click_count >= 2
                                    || this
                                        .last_img_click_at
                                        .map(|t| t.elapsed() < Duration::from_millis(320))
                                        .unwrap_or(false);
                                this.last_img_click_at = Some(Instant::now());
                                if is_dbl {
                                    this.image_scale = if this.image_scale > 1.2 { 1.0 } else { 2.0 };
                                    this.image_pan_x = 0.0;
                                    this.image_pan_y = 0.0;
                                } else {
                                    this.image_dragging = true;
                                    this.image_drag_start = (ev.position.x.into(), ev.position.y.into());
                                    this.image_pan_start = (this.image_pan_x, this.image_pan_y);
                                }
                                cx.notify();
                            }),
                            cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                                if this.image_dragging {
                                    let mx: f32 = ev.position.x.into();
                                    let my: f32 = ev.position.y.into();
                                    this.image_pan_x = this.image_pan_start.0 + (mx - this.image_drag_start.0);
                                    this.image_pan_y = this.image_pan_start.1 + (my - this.image_drag_start.1);
                                    cx.notify();
                                }
                            }),
                            cx.listener(|this, _ev: &MouseUpEvent, _, _| {
                                this.image_dragging = false;
                            }),
                        )
                        .into_any_element()
                    }
                } else {
                    v_flex()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .gap(px(10.0))
                        .px(px(18.0))
                        .child(lucide_svg("image", 30.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_center()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .text_color(pal.text_secondary)
                                .child(if self.payload.design_fallback || self.payload.image_fallback_failed {
                                    i18n::tr_zh(
                                        "暂无法直接解码该图像格式，请按 Enter 使用专业软件打开",
                                    )
                                } else {
                                    i18n::tr_zh("正在解码高分辨率图像…")
                                }),
                        )
                        .into_any_element()
                }
            }
            "code" => self.render_code_editor_view(pal, cx).into_any_element(),
            "html" => {
                if self.html_text_mode {
                    let plain = strip_html_tags_readable(&self.payload.content);
                    ql_scroll_frame(
                        "ql-html-text-scrollbar",
                        &self.content_scroll,
                        ScrollbarAxis::Vertical,
                        pal,
                        v_flex()
                            .id("ql-html-text-scroll")
                            .size_full()
                            .p(px(24.0))
                            .overflow_y_scroll()
                            .track_scroll(&self.content_scroll)
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(860.0))
                                    .mx_auto()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(self.code_font_size.max(12.5)))
                                    .line_height(crate::typography::spx(22.0))
                                    .text_color(pal.text_primary)
                                    .child(plain),
                            ),
                    )
                    .into_any_element()
                } else {
                    self.render_code_editor_view(pal, cx).into_any_element()
                }
            }
            "markdown" | "document" => {
                if self.markdown_source_mode && self.payload.file_type == "markdown" {
                    self.render_code_editor_view(pal, cx).into_any_element()
                } else {
                    let view_entity = cx.entity().downgrade();
                    ql_scroll_frame(
                        "ql-md-scrollbar",
                        &self.content_scroll,
                        ScrollbarAxis::Vertical,
                        pal,
                        v_flex()
                            .id("ql-md-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.content_scroll)
                            .bg(pal.surface_bg)
                            .child(render_markdown_document(
                                &self.md_blocks,
                                &self.payload.embedded_images,
                                &self.embed_image_cache,
                                self.payload.has_inline_image_markers,
                                self.code_font_size,
                                pal,
                                move |code, cx| {
                                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(code));
                                    if let Some(ent) = view_entity.upgrade() {
                                        let _ = ent.update(cx, |this, cx| {
                                            this.push_toast(i18n::tr_zh_str("已复制代码块内容"));
                                            cx.notify();
                                        });
                                    }
                                },
                            )),
                    )
                    .into_any_element()
                }
            }
            "csv" => {
                if self.csv_source_mode {
                    self.render_code_editor_view(pal, cx).into_any_element()
                } else if let Some(ref sh) = self.csv_sheet {
                    let view_entity = cx.entity().downgrade();
                    let sheets = std::slice::from_ref(sh);
                    render_spreadsheet_table_view(
                        sheets,
                        0,
                        1,
                        true,
                        &self.find_query,
                        &self.content_scroll,
                        pal,
                        |_, _| {},
                        move |cell, cx| {
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(cell));
                            if let Some(ent) = view_entity.upgrade() {
                                let _ = ent.update(cx, |this, cx| {
                                    this.push_toast(i18n::tr_zh_str("已复制单元格内容"));
                                    cx.notify();
                                });
                            }
                        },
                    )
                    .into_any_element()
                } else {
                    self.render_code_editor_view(pal, cx).into_any_element()
                }
            }
            "spreadsheet" => {
                let ent_sheet = cx.entity().downgrade();
                let ent_copy = cx.entity().downgrade();
                render_spreadsheet_table_view(
                    &self.payload.sheets,
                    self.active_sheet_idx,
                    self.payload.total_sheet_count,
                    false,
                    &self.find_query,
                    &self.content_scroll,
                    pal,
                    move |idx, cx| {
                        if let Some(ent) = ent_sheet.upgrade() {
                            let _ = ent.update(cx, |this, cx| {
                                this.active_sheet_idx = idx;
                                reset_scroll_handle(&this.content_scroll);
                                cx.notify();
                            });
                        }
                    },
                    move |cell, cx| {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(cell));
                        if let Some(ent) = ent_copy.upgrade() {
                            let _ = ent.update(cx, |this, cx| {
                                this.push_toast(i18n::tr_zh_str("已复制单元格内容"));
                                cx.notify();
                            });
                        }
                    },
                )
                .into_any_element()
            }
            "presentation" => {
                if let Some(ref pres) = self.payload.presentation {
                    let ent_sel = cx.entity().downgrade();
                    let ent_notes = cx.entity().downgrade();
                    render_presentation_view(
                        pres,
                        self.active_slide_idx,
                        self.show_slide_notes,
                        &self.ppt_sidebar_scroll,
                        &self.content_scroll,
                        pal,
                        move |idx, cx| {
                            if let Some(ent) = ent_sel.upgrade() {
                                let _ = ent.update(cx, |this, cx| {
                                    this.active_slide_idx = idx;
                                    reset_scroll_handle(&this.content_scroll);
                                    cx.notify();
                                });
                            }
                        },
                        move |cx| {
                            if let Some(ent) = ent_notes.upgrade() {
                                let _ = ent.update(cx, |this, cx| {
                                    this.show_slide_notes = !this.show_slide_notes;
                                    cx.notify();
                                });
                            }
                        },
                    )
                    .into_any_element()
                } else {
                    div().size_full().into_any_element()
                }
            }
            "pdf" => {
                let ent_go = cx.entity().downgrade();
                let ent_open = cx.entity().downgrade();
                render_pdf_pages_view(
                    self.payload.pdf_page_count,
                    self.pdf_active_page,
                    self.pdf_zoom,
                    self.payload.pdf_password_protected,
                    &self.pdf_page_cache,
                    &self.pdf_loading_pages,
                    &self.content_scroll,
                    pal,
                    move |p, cx| {
                        if let Some(ent) = ent_go.upgrade() {
                            let _ = ent.update(cx, |this, cx| this.go_pdf_page(p, cx));
                        }
                    },
                    move |cx| {
                        if let Some(ent) = ent_open.upgrade() {
                            let _ = ent.update(cx, |this, cx| this.open_default_and_hide(cx));
                        }
                    },
                )
                .into_any_element()
            }
            "folder" => {
                let ent_open = cx.entity().downgrade();
                let ent_sort = cx.entity().downgrade();
                render_folder_browser_view(
                    &self.payload.folder_children,
                    self.payload.folder_total_dirs,
                    self.payload.folder_total_files,
                    &self.payload.folder_direct_size_label,
                    self.folder_sort,
                    &self.find_query,
                    &self.content_scroll,
                    pal,
                    move |child_path, cx| {
                        if let Some(ent) = ent_open.upgrade() {
                            let _ = ent.update(cx, |this, cx| {
                                this.load_file(child_path, true, true, cx);
                            });
                        }
                    },
                    move |sb, cx| {
                        if let Some(ent) = ent_sort.upgrade() {
                            let _ = ent.update(cx, |this, cx| {
                                this.folder_sort = sb;
                                reset_scroll_handle(&this.content_scroll);
                                cx.notify();
                            });
                        }
                    },
                )
                .into_any_element()
            }
            "archive" => {
                if let Some(ref arch) = self.payload.archive_data {
                    let ent_all = cx.entity().downgrade();
                    let ent_one = cx.entity().downgrade();
                    render_archive_browser_view(
                        arch,
                        self.payload.size,
                        &self.find_query,
                        self.archive_extracting,
                        &self.content_scroll,
                        pal,
                        move |cx| {
                            if let Some(ent) = ent_all.upgrade() {
                                let _ = ent.update(cx, |this, cx| this.trigger_archive_extract(None, cx));
                            }
                        },
                        move |entry, cx| {
                            if let Some(ent) = ent_one.upgrade() {
                                let _ = ent.update(cx, |this, cx| this.trigger_archive_extract(Some(entry), cx));
                            }
                        },
                    )
                    .into_any_element()
                } else {
                    div().size_full().into_any_element()
                }
            }
            "font" => {
                if let Some(ref f) = self.payload.font_data {
                    let ent_face = cx.entity().downgrade();
                    render_font_preview_view(
                        f,
                        self.active_font_face,
                        &self.find_query,
                        &self.content_scroll,
                        pal,
                        move |idx, cx| {
                            if let Some(ent) = ent_face.upgrade() {
                                let _ = ent.update(cx, |this, cx| {
                                    this.active_font_face = idx;
                                    reset_scroll_handle(&this.content_scroll);
                                    cx.notify();
                                });
                            }
                        },
                    )
                    .into_any_element()
                } else {
                    div().size_full().into_any_element()
                }
            }
            "audio" => {
                let ent_tog = cx.entity().downgrade();
                let ent_seek = cx.entity().downgrade();
                let ent_mute = cx.entity().downgrade();
                let ent_vol = cx.entity().downgrade();
                render_audio_player_view(
                    &self.payload.name,
                    &self.payload.extension,
                    self.payload.media_meta.as_ref(),
                    self.audio_player.is_opened(),
                    self.audio_playing,
                    self.audio_pos_ms,
                    self.audio_dur_ms,
                    self.audio_player.volume_pct(),
                    self.audio_player.is_muted(),
                    self.audio_player.last_error(),
                    pal,
                    move |cx| {
                        if let Some(ent) = ent_tog.upgrade() {
                            let _ = ent.update(cx, |this, cx| {
                                this.audio_playing = this.audio_player.toggle();
                                this.sync_state_to_cpp();
                                cx.notify();
                            });
                        }
                    },
                    move |ratio, cx| {
                        if let Some(ent) = ent_seek.upgrade() {
                            let _ = ent.update(cx, |this, cx| {
                                let target = (this.audio_dur_ms as f32 * ratio).round() as u64;
                                this.audio_player.seek_ms(target);
                                this.audio_pos_ms = target;
                                cx.notify();
                            });
                        }
                    },
                    move |cx| {
                        if let Some(ent) = ent_mute.upgrade() {
                            let _ = ent.update(cx, |this, cx| {
                                this.audio_player.toggle_mute();
                                cx.notify();
                            });
                        }
                    },
                    move |vol, cx| {
                        if let Some(ent) = ent_vol.upgrade() {
                            let _ = ent.update(cx, |this, cx| {
                                this.audio_player.set_volume_pct(vol);
                                cx.notify();
                            });
                        }
                    },
                )
                .into_any_element()
            }
            "video" => {
                let ent_sel = cx.entity().downgrade();
                let ent_open = cx.entity().downgrade();
                render_video_preview_view(
                    self.video_probe.as_ref(),
                    self.payload.media_meta.as_ref(),
                    self.video_poster_image.clone(),
                    &self.video_frame_images,
                    self.video_selected_frame,
                    self.video_probing,
                    &self.content_scroll,
                    pal,
                    move |idx, cx| {
                        if let Some(ent) = ent_sel.upgrade() {
                            let _ = ent.update(cx, |this, cx| {
                                this.video_selected_frame = idx;
                                cx.notify();
                            });
                        }
                    },
                    move |cx| {
                        if let Some(ent) = ent_open.upgrade() {
                            let _ = ent.update(cx, |this, cx| this.open_default_and_hide(cx));
                        }
                    },
                )
                .into_any_element()
            }
            "cad_dxf" => self.render_dxf_full_view(pal, cx).into_any_element(),
            "model_3d" => self.render_mesh_3d_full_view(pal, cx).into_any_element(),
            _ => {
                // binary / office_legacy 降级 / 未知格式专业检视卡
                let ent_hex = cx.entity().downgrade();
                let ent_lnk = cx.entity().downgrade();
                let ent_open = cx.entity().downgrade();
                let ent_lock = cx.entity().downgrade();
                render_binary_inspector_view(
                    &self.payload.name,
                    &self.payload.extension,
                    &self.payload.formatted_size,
                    &self.payload.modified,
                    self.payload.pe_info.as_ref(),
                    self.payload.lnk_info.as_ref(),
                    &self.payload.hex_dump_formatted,
                    &self.payload.hex_dump,
                    self.show_hex_dump,
                    &self.content_scroll,
                    pal,
                    move |cx| {
                        if let Some(ent) = ent_hex.upgrade() {
                            let _ = ent.update(cx, |this, cx| {
                                this.show_hex_dump = !this.show_hex_dump;
                                cx.notify();
                            });
                        }
                    },
                    move |target, cx| {
                        if let Some(ent) = ent_lnk.upgrade() {
                            let _ = ent.update(cx, |this, cx| {
                                this.load_file(target, true, true, cx);
                            });
                        }
                    },
                    move |cx| {
                        if let Some(ent) = ent_open.upgrade() {
                            let _ = ent.update(cx, |this, cx| this.open_default_and_hide(cx));
                        }
                    },
                    move |cx| {
                        if let Some(ent) = ent_lock.upgrade() {
                            let _ = ent.update(cx, |this, cx| this.open_file_locksmith(cx));
                        }
                    },
                )
                .into_any_element()
            }
        }
    }

    fn footer_meta_summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.payload.formatted_size.is_empty() {
            parts.push(ltr_isolate(&self.payload.formatted_size).to_string());
        }
        if !self.payload.modified.is_empty() && self.payload.modified != "-" {
            parts.push(ltr_isolate(&self.payload.modified).to_string());
        }
        if self.is_image_like() {
            if let Some(ref f) = self.loaded_image {
                if f.width > 0 && f.height > 0 {
                    parts.push(ltr_isolate(&format!("{}×{}", f.width, f.height)).to_string());
                }
            }
            parts.push(ltr_isolate(&format!("{:.0}%", self.image_scale * 100.0)).to_string());
            if self.image_rotate_deg != 0 {
                parts.push(ltr_isolate(&format!("{}°", self.image_rotate_deg)).to_string());
            }
            if !self.payload.design_meta.is_empty() {
                parts.push(self.payload.design_meta.clone());
            }
        } else if matches!(self.payload.file_type.as_str(), "code" | "markdown" | "html") {
            if !self.payload.encoding.is_empty() {
                parts.push(ltr_isolate(&self.payload.encoding).to_string());
            }
            let lines_s = self.code_lines.len().to_string();
            parts.push(i18n::tr_zh_fmt_str(
                "{{count}} 行",
                &[("count", lines_s.as_str())],
            ));
            let lang_label = if self.payload.file_type == "markdown" {
                "Markdown"
            } else {
                CodeLang::from_ext(&self.payload.extension).display_name()
            };
            parts.push(ltr_isolate(lang_label).to_string());
        } else if self.payload.file_type == "pdf" && self.payload.pdf_page_count > 0 {
            let p_s = (self.pdf_active_page + 1).to_string();
            let t_s = self.payload.pdf_page_count.to_string();
            parts.push(i18n::tr_zh_fmt_str(
                "第 {{page}} / {{total}} 页",
                &[("page", p_s.as_str()), ("total", t_s.as_str())],
            ));
            parts.push(ltr_isolate(&format!("{:.0}%", self.pdf_zoom * 100.0)).to_string());
        }
        parts.join("  ·  ")
    }
}

impl Render for QuickLookAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        let cur_loc = i18n::locale_code();
        if cur_loc != self.last_locale_code {
            self.last_locale_code = cur_loc;
            self.find_input.update(cx, |s, cx| {
                s.set_placeholder(i18n::tr_zh("页内搜索 / 过滤关键词…"), window, cx);
            });
        }
        let rtl = is_rtl();

        let pal = crate::window_shell::palette_for_main_window(self.dark, &self.accent, window);
        let vp = window.viewport_size();
        let vp_w: f32 = vp.width.into();
        let vp_h: f32 = vp.height.into();
        if (vp_w - self.last_known_win_size.0).abs() > 24.0
            || (vp_h - self.last_known_win_size.1).abs() > 24.0
        {
            if self.shown_at.elapsed() > Duration::from_millis(900) {
                self.user_resized_in_session = true;
            }
            self.last_known_win_size = (vp_w, vp_h);
        }

        let stage_h = (vp_h - 70.0 - if self.find_bar_open { 38.0 } else { 0.0 }).max(180.0);
        let is_img = self.is_image_like();
        let ft = self.payload.file_type.as_str();
        let can_search_bar = matches!(
            ft,
            "code" | "markdown" | "document" | "html" | "csv" | "spreadsheet" | "folder" | "archive"
        );
        let has_mode_pill = matches!(ft, "markdown" | "csv" | "html");
        let has_code_tools =
            matches!(ft, "code" | "html") || (ft == "markdown" && self.markdown_source_mode);
        let show_back = !self.nav_stack.is_empty();
        let badge_label = self.payload.type_badge_label();
        let eff_vp_w = if vp_w >= 200.0 {
            vp_w
        } else {
            self.last_known_win_size.0.max(780.0)
        };
        let tb = compute_quicklook_titlebar_layout(QuickLookTitlebarInput {
            viewport_w: eff_vp_w,
            is_image: is_img,
            has_native_office_toggle: self.payload.native_preview_available,
            has_mode_pill,
            has_code_tools,
            has_search_btn: can_search_bar,
            show_back_btn: show_back,
            badge_char_len: badge_label.chars().count(),
            ui_scale: crate::typography::current_ui_scale_factor(),
        });
        let compact_bar = tb.compact_bar;
        let compact_img_pills = tb.compact_image_pills;
        let pinned_now = self.pinned;

        v_flex()
            .id("ql-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(pal.window_bg)
            .on_key_down(cx.listener(Self::handle_key_down))
            // 1. 顶部一体化原生标题操作栏（复用 gpui-component TitleBar 原生最小化/最大化/关闭三键，零重复控制键）
            //    外层 h_dir 显式绑定 bar_content_max_w + min_w_0 + overflow_hidden，阻断 TitleBar 内层 flex_shrink_0 容器被长文件名撑爆
            .child(
                TitleBar::new().child(
                    h_dir()
                        .w(px(tb.bar_content_max_w))
                        .max_w(px(tb.bar_content_max_w))
                        .min_w_0()
                        .overflow_hidden()
                        .items_center()
                        .justify_between()
                        .when(!rtl, |d| d.pr(px(8.0)))
                        .when(rtl, |d| d.pl(px(8.0)))
                        .gap(px(8.0))
                        // 起始端：返回按钮 + 文件图标 + 文件名（硬上限自动省略 + Tooltip）+ 类型胶囊
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .max_w(px(tb.left_group_max_w))
                                .overflow_hidden()
                                .gap(px(7.0))
                                .items_center()
                                .when(show_back, |r| {
                                    r.child(titlebar_clickable(
                                        h_dir()
                                            .id("ql-nav-back")
                                            .flex_shrink_0()
                                            .h(px(26.0))
                                            .px(px(8.0))
                                            .gap(px(4.0))
                                            .rounded(px(R_CHIP))
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(prev) = this.nav_stack.pop() {
                                                    this.load_file(prev, true, false, cx);
                                                }
                                            }))
                                            .child(
                                                lucide_svg(icon_arrow_back(), 12.5)
                                                    .flex_shrink_0()
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.accent_text)
                                                    .whitespace_nowrap()
                                                    .child(i18n::tr_zh("返回")),
                                            ),
                                    ))
                                })
                                .child(
                                    div()
                                        .size(px(26.0))
                                        .flex_shrink_0()
                                        .rounded(px(6.0))
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent_border)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(lucide_svg(self.payload.icon_name(), 14.0).text_color(pal.accent_text)),
                                )
                                .child(
                                    truncated_text_with_tooltip(
                                        "ql-title-filename",
                                        self.payload.name.clone(),
                                        crate::typography::TYPE_BODY,
                                        FontWeight::BOLD,
                                        pal.text_primary,
                                    )
                                    .flex_1()
                                    .min_w_0()
                                    .max_w(px(tb.filename_max_w))
                                    .overflow_hidden(),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(6.5))
                                        .py(px(1.5))
                                        .rounded(px(4.0))
                                        .bg(pal.control_track)
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(ltr_isolate(&badge_label)),
                                ),
                        )
                        // 末端：格式专属工具 + 通用操作 + 置顶（flex_shrink_0 永不与文件名重叠）
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(4.0))
                                .items_center()
                                // Office 原生 COM 视图切换
                                .when(self.payload.native_preview_available, |r| {
                                    r.child(titlebar_clickable(
                                        segmented_track(pal)
                                            .flex_row_dir()
                                            .child(
                                                segmented_item(
                                                    "ql-off-fast",
                                                    i18n::tr_zh_str("极速"),
                                                    !self.office_native_mode,
                                                    22.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if this.office_native_mode {
                                                        this.toggle_office_native_mode(cx);
                                                    }
                                                })),
                                            )
                                            .child(
                                                segmented_item(
                                                    "ql-off-native",
                                                    i18n::tr_zh_str("原生"),
                                                    self.office_native_mode,
                                                    22.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if !this.office_native_mode {
                                                        this.toggle_office_native_mode(cx);
                                                    }
                                                })),
                                            ),
                                    ))
                                })
                                // Markdown / CSV / HTML 双视图切换
                                .when(ft == "markdown", |r| {
                                    r.child(titlebar_clickable(
                                        ql_tool_pill(
                                            "ql-md-mode",
                                            if self.markdown_source_mode { "code-2" } else { "book-open" },
                                            if self.markdown_source_mode {
                                                i18n::tr_zh("源码")
                                            } else {
                                                i18n::tr_zh("阅读")
                                            },
                                            self.markdown_source_mode,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.markdown_source_mode = !this.markdown_source_mode;
                                            cx.notify();
                                        })),
                                    ))
                                })
                                .when(ft == "csv", |r| {
                                    r.child(titlebar_clickable(
                                        ql_tool_pill(
                                            "ql-csv-mode",
                                            if self.csv_source_mode { "code-2" } else { "table-2" },
                                            if self.csv_source_mode {
                                                i18n::tr_zh("源码")
                                            } else {
                                                i18n::tr_zh("表格")
                                            },
                                            self.csv_source_mode,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.csv_source_mode = !this.csv_source_mode;
                                            cx.notify();
                                        })),
                                    ))
                                })
                                .when(ft == "html", |r| {
                                    r.child(titlebar_clickable(
                                        ql_tool_pill(
                                            "ql-html-mode",
                                            if self.html_text_mode { "file-text" } else { "code-2" },
                                            if self.html_text_mode {
                                                i18n::tr_zh("阅读")
                                            } else {
                                                i18n::tr_zh("源码")
                                            },
                                            self.html_text_mode,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.html_text_mode = !this.html_text_mode;
                                            cx.notify();
                                        })),
                                    ))
                                })
                                // 图片专属工具组：长图阅读切换 / 旋转 / 翻转 / 背景模式 / 复制图 / 贴图 / OCR
                                .when(is_img, |r| {
                                    let is_tall_img = self
                                        .loaded_image
                                        .as_ref()
                                        .map(|f| is_tall_scroll_image(f.width, f.height))
                                        .unwrap_or(false);
                                    r.when(is_tall_img, |r2| {
                                        let tall_icon = if self.tall_image_scroll_mode {
                                            "file-text"
                                        } else {
                                            "maximize-2"
                                        };
                                        r2.child(titlebar_clickable(
                                            if compact_img_pills {
                                                ql_icon_btn(
                                                    "ql-img-tall-mode",
                                                    tall_icon,
                                                    self.tall_image_scroll_mode,
                                                    pal,
                                                )
                                            } else {
                                                ql_tool_pill(
                                                    "ql-img-tall-mode",
                                                    tall_icon,
                                                    if self.tall_image_scroll_mode {
                                                        i18n::tr_zh("长图阅读")
                                                    } else {
                                                        i18n::tr_zh("整图适应")
                                                    },
                                                    self.tall_image_scroll_mode,
                                                    pal,
                                                )
                                            }
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh(
                                                    "切换长图滚动阅读 / 整图缩放适应",
                                                ))
                                                .build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.tall_image_scroll_mode =
                                                    !this.tall_image_scroll_mode;
                                                this.image_scale = 1.0;
                                                this.image_pan_x = 0.0;
                                                this.image_pan_y = 0.0;
                                                reset_scroll_handle(&this.content_scroll);
                                                cx.notify();
                                            })),
                                        ))
                                    })
                                    .child(titlebar_clickable(
                                        ql_icon_btn("ql-img-rot", "rotate-cw", false, pal)
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh("顺时针旋转 90° (R)"))
                                                    .build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.image_rotate_deg = (this.image_rotate_deg + 90) % 360;
                                                this.spawn_image_decode_task(this.load_seq);
                                                cx.notify();
                                            })),
                                    ))
                                    .child(titlebar_clickable(
                                        ql_icon_btn("ql-img-fliph", "flip-horizontal-2", self.image_flip_h, pal)
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh("水平翻转 (H)")).build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.image_flip_h = !this.image_flip_h;
                                                this.spawn_image_decode_task(this.load_seq);
                                                cx.notify();
                                            })),
                                    ))
                                    .child(titlebar_clickable(
                                        if compact_img_pills {
                                            ql_icon_btn(
                                                "ql-img-bg",
                                                "grid-2x2",
                                                self.image_bg_mode != ImageBgMode::Checkerboard,
                                                pal,
                                            )
                                        } else {
                                            ql_tool_pill(
                                                "ql-img-bg",
                                                "grid-2x2",
                                                self.image_bg_mode.label(),
                                                false,
                                                pal,
                                            )
                                        }
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::tr_zh("切换预览背景 (T)")).build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.image_bg_mode = this.image_bg_mode.next();
                                            cx.notify();
                                        })),
                                    ))
                                    .child(titlebar_clickable(
                                        ql_icon_btn("ql-img-copy", "copy", false, pal)
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh("复制图片 (Ctrl+C)")).build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| this.copy_image(cx))),
                                    ))
                                    .child(titlebar_clickable(
                                        if compact_img_pills {
                                            ql_icon_btn("ql-img-pin", "pin", false, pal)
                                        } else {
                                            ql_tool_pill("ql-img-pin", "pin", i18n::tr_zh("贴图"), false, pal)
                                        }
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::tr_zh("桌面置顶贴图 (P)")).build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| this.pin_image_to_desktop(cx))),
                                    ))
                                    .child(titlebar_clickable(
                                        if compact_img_pills {
                                            ql_icon_btn("ql-img-ocr", "scan-text", false, pal)
                                        } else {
                                            ql_tool_pill("ql-img-ocr", "scan-text", "OCR", false, pal)
                                        }
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::tr_zh("离线 OCR 识别图片文字"))
                                                .build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| this.ocr_current_image(cx))),
                                    ))
                                })
                                // 代码/文本专属：换行 / 行号 / 页内搜索
                                .when(matches!(ft, "code" | "html") || (ft == "markdown" && self.markdown_source_mode), |r| {
                                    r.child(titlebar_clickable(
                                        ql_icon_btn("ql-code-wrap", "wrap-text", self.word_wrap, pal)
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh("切换自动换行 (W)")).build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.word_wrap = !this.word_wrap;
                                                cx.notify();
                                            })),
                                    ))
                                    .child(titlebar_clickable(
                                        ql_icon_btn("ql-code-ln", "list-ordered", self.show_line_numbers, pal)
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh("显示/隐藏行号 (L)")).build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.show_line_numbers = !this.show_line_numbers;
                                                cx.notify();
                                            })),
                                    ))
                                })
                                .when(can_search_bar, |r| {
                                    r.child(titlebar_clickable(
                                        ql_icon_btn("ql-find-toggle", "search", self.find_bar_open, pal)
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh("页内搜索 / 过滤 (Ctrl+F)"))
                                                    .build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.find_bar_open = !this.find_bar_open;
                                                if this.find_bar_open {
                                                    this.find_input.update(cx, |inp, cx| inp.focus(window, cx));
                                                }
                                                cx.notify();
                                            })),
                                    ))
                                })
                                // 通用核心动作：打开 / 打开方式 / 定位 / 复制路径
                                .child(titlebar_clickable(
                                    h_dir()
                                        .id("ql-act-open")
                                        .flex_shrink_0()
                                        .h(px(26.0))
                                        .px(px(if compact_bar { 7.0 } else { 10.0 }))
                                        .gap(px(5.0))
                                        .rounded(px(R_CHIP))
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(pal.accent)
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::tr_zh("使用默认程序打开 (Enter)"))
                                                .build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| this.open_default_and_hide(cx)))
                                        .child(lucide_svg("external-link", 12.5).flex_shrink_0().text_color(gpui_kit::white()))
                                        .when(!compact_bar, |el| {
                                            el.child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(gpui_kit::white())
                                                    .whitespace_nowrap()
                                                    .child(i18n::tr_zh("打开")),
                                            )
                                        }),
                                ))
                                .child(titlebar_clickable(
                                    ql_icon_btn("ql-act-openwith", "app-window", false, pal)
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::tr_zh("选择打开方式")).build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| this.open_with_dialog(cx))),
                                ))
                                .child(titlebar_clickable(
                                    ql_icon_btn("ql-act-locate", "folder-open", false, pal)
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::tr_zh("在文件夹中定位 (Ctrl+Enter)"))
                                                .build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| this.show_in_folder_and_hide(cx))),
                                ))
                                .child(titlebar_clickable(
                                    ql_icon_btn("ql-act-copypath", "link", false, pal)
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::tr_zh("复制完整路径 (Ctrl+C)"))
                                                .build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| this.copy_path(cx))),
                                ))
                                .child(div().w(px(1.0)).h(px(16.0)).mx(px(2.0)).bg(pal.border_hairline))
                                // 窗口置顶锁定（原生最小化/最大化/关闭由 TitleBar 右侧内置三键统一承载）
                                .child(titlebar_clickable(
                                    ql_icon_btn("ql-win-pin", "pin", self.pinned, pal)
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(if pinned_now {
                                                i18n::tr_zh("取消置顶锁定 (P)")
                                            } else {
                                                i18n::tr_zh("置顶锁定窗口 (P)")
                                            })
                                            .build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| this.toggle_window_pin(cx))),
                                )),
                        ),
                ),
            )
            // 2. 页内实时搜索 / 过滤条（Ctrl+F 呼出）
            .when(self.find_bar_open, |root| {
                let total_m = self.find_matches.len();
                let cur_m = if total_m == 0 { 0 } else { self.find_active_idx + 1 };
                let cur_s = cur_m.to_string();
                let total_s = total_m.to_string();
                root.child(
                    h_dir()
                        .w_full()
                        .h(px(38.0))
                        .px(px(14.0))
                        .gap(px(8.0))
                        .flex_shrink_0()
                        .bg(pal.surface_elevated)
                        .border_b_1()
                        .border_color(pal.border_hairline)
                        .items_center()
                        .child(lucide_svg("search", 13.5).flex_shrink_0().text_color(pal.accent_text))
                        .child(div().flex_1().min_w_0().max_w(px(340.0)).child(t3k_input(&self.find_input, BTN_H_COMPACT).cleanable(true)))
                        .when(matches!(ft, "code" | "markdown" | "html"), |r| {
                            r.child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .whitespace_nowrap()
                                    .child(i18n::tr_zh_fmt(
                                        "{{cur}} / {{total}} 行命中",
                                        &[("cur", cur_s.as_str()), ("total", total_s.as_str())],
                                    )),
                            )
                        })
                        .child(
                            ql_icon_btn("ql-find-close", "x", false, pal)
                                .tooltip(|w, cx| {
                                    Tooltip::new(i18n::tr_zh("关闭搜索 (Esc)")).build(w, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.find_bar_open = false;
                                    this.find_query.clear();
                                    this.find_matches.clear();
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                })),
                        ),
                )
            })
            // 3. 中央主预览舞台 + 上一项/下一项切文件悬浮箭头（RTL 逻辑镜像）+ Toast 提示
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(self.render_main_stage(vp_w, stage_h, pal, cx))
                    // 逻辑起始端悬浮「上一个文件」按钮（LTR 靠左 chevron-left / RTL 靠右 chevron-right）
                    .child(
                        div()
                            .id("ql-float-prev")
                            .absolute()
                            .when(!rtl, |d| d.left(px(10.0)))
                            .when(rtl, |d| d.right(px(10.0)))
                            .top(px((stage_h * 0.5 - 18.0).max(16.0)))
                            .size(px(34.0))
                            .rounded(px(99.0))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .shadow_md()
                            .opacity(0.68)
                            .hover(|s| s.opacity(1.0).bg(pal.accent_soft))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(|w, cx| {
                                Tooltip::new(i18n::tr_zh("上一个文件 (Alt+↑)")).build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.step_sibling(-1, cx)))
                            .child(lucide_svg(icon_chevron_back(), 16.0).text_color(pal.text_primary)),
                    )
                    // 逻辑末端悬浮「下一个文件」按钮（LTR 靠右 chevron-right / RTL 靠左 chevron-left）
                    .child(
                        div()
                            .id("ql-float-next")
                            .absolute()
                            .when(!rtl, |d| d.right(px(10.0)))
                            .when(rtl, |d| d.left(px(10.0)))
                            .top(px((stage_h * 0.5 - 18.0).max(16.0)))
                            .size(px(34.0))
                            .rounded(px(99.0))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .shadow_md()
                            .opacity(0.68)
                            .hover(|s| s.opacity(1.0).bg(pal.accent_soft))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(|w, cx| {
                                Tooltip::new(i18n::tr_zh("下一个文件 (Alt+↓)")).build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.step_sibling(1, cx)))
                            .child(lucide_svg(icon_chevron_forward(), 16.0).text_color(pal.text_primary)),
                    )
                    // 多页设计图（如 CDR 多页）底部悬浮翻页胶囊
                    .when(self.payload.image_pages.len() > 1, |root| {
                        let cur_p = self.image_page_idx;
                        let tot_p = self.payload.image_pages.len();
                        root.child(
                            h_dir()
                                .absolute()
                                .bottom(px(14.0))
                                .left(px((vp_w * 0.5 - 88.0).max(16.0)))
                                .px(px(10.0))
                                .py(px(4.0))
                                .gap(px(8.0))
                                .rounded(px(99.0))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .shadow_md()
                                .items_center()
                                .child(
                                    ql_icon_btn("ql-imgpage-prev", icon_chevron_back(), false, pal).on_click(cx.listener(
                                        |this, _, _, cx| {
                                            if this.image_page_idx > 0 {
                                                this.image_page_idx -= 1;
                                                this.spawn_image_decode_task(this.load_seq);
                                                cx.notify();
                                            }
                                        },
                                    )),
                                )
                                .child(
                                    div()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(ltr_isolate(&format!("{} / {}", cur_p + 1, tot_p))),
                                )
                                .child(
                                    ql_icon_btn("ql-imgpage-next", icon_chevron_forward(), false, pal).on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if this.image_page_idx + 1 < tot_p {
                                                this.image_page_idx += 1;
                                                this.spawn_image_decode_task(this.load_seq);
                                                cx.notify();
                                            }
                                        },
                                    )),
                                ),
                        )
                    })
                    // Toast 操作反馈胶囊
                    .when_some(self.toast_notice.as_ref().map(|(m, _)| m.clone()), |root, msg| {
                        root.child(
                            h_dir()
                                .absolute()
                                .bottom(px(14.0))
                                .when(!rtl, |d| d.right(px(16.0)))
                                .when(rtl, |d| d.left(px(16.0)))
                                .max_w(px(480.0))
                                .overflow_hidden()
                                .px(px(12.0))
                                .py(px(6.0))
                                .gap(px(6.0))
                                .rounded(px(8.0))
                                .bg(pal.popover_bg)
                                .border_1()
                                .border_color(pal.accent_border)
                                .shadow_lg()
                                .items_center()
                                .child(
                                    lucide_svg("check-circle-2", 13.0)
                                        .flex_shrink_0()
                                        .text_color(pal.accent_text),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(msg),
                                ),
                        )
                    }),
            )
            // 4. 底部信息与拟物快捷键状态栏
            .child(flat_divider(pal))
            .child(
                desktop_status_bar(pal)
                    .flex_row_dir()
                    .h(px(32.0))
                    .px(px(14.0))
                    .gap(px(10.0))
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .font_family(cached_mono_font_family())
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_secondary)
                            .truncate()
                            .child(self.footer_meta_summary()),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(10.0))
                            .items_center()
                            .child(footer_key_hint("Space", i18n::tr_zh("关闭"), pal))
                            .child(footer_key_hint("Enter", i18n::tr_zh("打开"), pal))
                            .when(!compact_bar, |r| {
                                r.child(footer_key_hint("Alt+↑↓", i18n::tr_zh("切文件"), pal))
                                    .child(footer_key_hint(
                                        "P",
                                        if is_img {
                                            i18n::tr_zh("贴图")
                                        } else {
                                            i18n::tr_zh("置顶")
                                        },
                                        pal,
                                    ))
                            }),
                    ),
            )
    }
}
