// ─────────────────────────────────────────────────────────────────────────────
// search_view.rs — Tools3000 全局秒搜 (Raycast × Spotlight 2026 双栏指挥台)
//
// 核心架构与世界级体验：
//   1. 彻底修复无响应痛点：
//      - 双重变更检测（InputEvent::Change + render 值比对），确保中文 IME 组字上屏 100% 触发；
//      - 严格发送后端协议 searchMode = "name" | "both" | "content"；
//      - 侦测查询含 `\` 或 `/`（如 "建邦\账号密码"）时自动启用 matchPath=true，精准秒搜路径；
//      - 兼容搜索服务 DEMAND_START 冷唤醒（收到 initializing/starting 时自动短间隔重查）；
//      - 离线模式升级为多词元/路径分词检索，并明确展示联机状态徽标绝不静默误导；
//   2. 左右双栏世界级视觉：
//      - 左侧高密度彩色 Squircle 文件流 + 浮起投影选中卡 + 3px 品牌发光指示条；
//      - 右侧 Live Inspector 实时文件检视器（大图标舞台、完整路径、元信息、打开/定位/复制三键）；
//      - 完整键盘驾驭（Up/Down 选择、Enter 打开、Ctrl+Enter 定位、Ctrl+C 复制路径）。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex, Icon, IconName, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, ClipboardItem, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;

use crate::host_router::is_ipc_connected;
use crate::theme_bridge::{apply_gpui_theme, GpuiPalette};
use crate::ui_primitives::{
    card_shadows, elevated_card, icon_squircle, kbd_cap, pill_shadows, status_pill,
};

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub name: String,
    pub path: String,
    pub parent_dir: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub modified_label: String,
    pub category: &'static str,
    pub ext_label: String,
}

fn format_size(bytes: u64, is_dir: bool) -> String {
    if is_dir {
        return "文件夹".into();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn classify_ext(name: &str, is_dir: bool) -> &'static str {
    if is_dir {
        return "folder";
    }
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" | "psd" => "image",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "csv" => "doc",
        "mp4" | "mkv" | "mov" | "avi" | "webm" => "video",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" => "audio",
        "zip" | "7z" | "rar" | "tar" | "gz" => "archive",
        "exe" | "msi" | "lnk" | "bat" | "cmd" => "app",
        "rs" | "cpp" | "cc" | "h" | "hpp" | "ts" | "tsx" | "js" | "py" | "json" | "toml" | "yaml" => "code",
        _ => "file",
    }
}

fn visual_for_category(cat: &str, dark: bool) -> (IconName, u32, &'static str) {
    match cat {
        "folder" => (IconName::Folder, if dark { 0x60A5FA } else { 0x2563EB }, "文件夹"),
        "image" => (IconName::Frame, if dark { 0xFB7185 } else { 0xE11D48 }, "图片"),
        "doc" => (IconName::File, if dark { 0x34D399 } else { 0x059669 }, "文档"),
        "code" => (IconName::SquareTerminal, if dark { 0xA78BFA } else { 0x7C3AED }, "源码"),
        "app" => (IconName::LayoutDashboard, if dark { 0x22D3EE } else { 0x0891B2 }, "应用"),
        "archive" => (IconName::Inbox, if dark { 0xFBBF24 } else { 0xD97706 }, "压缩包"),
        "video" => (IconName::Frame, if dark { 0xF472B6 } else { 0xDB2777 }, "视频"),
        "audio" => (IconName::Sun, if dark { 0x818CF8 } else { 0x4F46E5 }, "音频"),
        _ => (IconName::File, if dark { 0x94A3B8 } else { 0x64748B }, "文件"),
    }
}

/// 严格对齐 src/service/main.cpp 的 searchMode 协议值（绝不传非法 "filename"）
pub fn canonical_backend_search_mode(ui_mode: &str) -> &'static str {
    match ui_mode {
        "content" => "content",
        "both" => "both",
        _ => "name",
    }
}

/// 判断查询是否显式带有路径分隔符（例如 `建邦\账号密码`），自动触发后端 matchPath
pub fn query_requests_path_match(query: &str) -> bool {
    query.contains('\\') || query.contains('/')
}

/// 判断按键是否为无修饰键的 Esc（用于即刻收起/关闭搜索指挥台，不误伤 Ctrl+Esc 等系统组合键）
pub fn should_dismiss_on_escape(key: &str, ctrl: bool, alt: bool, platform: bool) -> bool {
    key.eq_ignore_ascii_case("escape") && !ctrl && !alt && !platform
}

/// 将多词 / 反斜杠路径拆分为标准化词元（支持 "建邦\账号密码"、"建邦 账号密码"）
pub fn tokenize_search_query(query: &str) -> Vec<String> {
    query
        .split(|c: char| c.is_whitespace() || c == '\\' || c == '/')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_hit_from_json(v: &Value) -> Option<SearchHit> {
    let path = v
        .get("path")
        .or_else(|| v.get("fullPath"))
        .and_then(Value::as_str)?
        .to_string();
    let pb = PathBuf::from(&path);
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            pb.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.clone())
        });
    let parent_dir = pb
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let is_dir = v
        .get("isDir")
        .or_else(|| v.get("isDirectory"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let size_bytes = v.get("size").and_then(Value::as_u64).unwrap_or(0);
    let modified_label = v
        .get("modifiedTime")
        .or_else(|| v.get("mtime"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("已索引")
        .to_string();
    let category = classify_ext(&name, is_dir);
    let ext_label = if is_dir {
        "DIR".into()
    } else {
        pb.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_uppercase())
            .unwrap_or_else(|| "FILE".into())
    };
    Some(SearchHit {
        name,
        path,
        parent_dir,
        is_dir,
        size_bytes,
        modified_label,
        category,
        ext_label,
    })
}

fn standalone_local_scan(query: &str, category: &str, limit: usize) -> Vec<SearchHit> {
    let tokens = tokenize_search_query(query);
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let base = PathBuf::from(profile);
        roots.push(base.join("Desktop"));
        roots.push(base.join("Downloads"));
        roots.push(base.join("Documents"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }

    let mut hits = Vec::new();
    let mut stack: Vec<(PathBuf, u8)> = roots.into_iter().map(|p| (p, 0)).collect();
    let mut visited = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        if hits.len() >= limit || visited > 6000 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            visited += 1;
            if hits.len() >= limit || visited > 6000 {
                break;
            }
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "node_modules" || name == "target" || name == "build" {
                continue;
            }
            let path = ent.path();
            let meta = ent.metadata().ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            if is_dir && depth < 3 {
                stack.push((path.clone(), depth + 1));
            }
            let cat = classify_ext(&name, is_dir);
            if category != "all" && cat != category {
                continue;
            }
            let path_str = path.to_string_lossy().to_string();
            let path_lower = path_str.to_lowercase();
            let matched = tokens.is_empty() || tokens.iter().all(|tok| path_lower.contains(tok));
            if matched {
                let parent_dir = path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let ext_label = if is_dir {
                    "DIR".into()
                } else {
                    path.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_uppercase())
                        .unwrap_or_else(|| "FILE".into())
                };
                hits.push(SearchHit {
                    name,
                    path: path_str,
                    parent_dir,
                    is_dir,
                    size_bytes: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                    modified_label: "本地目录".into(),
                    category: cat,
                    ext_label,
                });
            }
        }
    }
    hits
}

struct PendingIpcPayload {
    seq: u64,
    hits: Vec<SearchHit>,
    elapsed_ms: u64,
    total_indexed: u64,
    initializing: bool,
    error: Option<String>,
}

pub struct SearchAppView {
    dark: bool,
    accent: String,
    query: String,
    search_mode: &'static str, // "name" | "content" | "both"
    category: &'static str,
    selected_idx: usize,
    elapsed_ms: u64,
    total_indexed: u64,
    searching: bool,
    service_initializing: bool,
    query_seq: u64,
    error_banner: Option<String>,
    action_notice: Option<String>,
    results: Vec<SearchHit>,
    pending_ipc_results: Arc<Mutex<Option<PendingIpcPayload>>>,

    query_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl SearchAppView {
    pub fn new(
        initial_query: Option<String>,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let init_q = initial_query.unwrap_or_default();
        let query_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx)
                .placeholder("输入文件名、拼音或路径（如 建邦\\账号密码 · 回车打开）");
            if !init_q.is_empty() {
                st = st.default_value(init_q.clone());
            }
            st
        });

        let pending_ipc_results = Arc::new(Mutex::new(None));
        let mut subs = Vec::new();
        let search_win_handle = window.window_handle();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() == search_win_handle
                && should_dismiss_on_escape(
                    ev.keystroke.key.as_str(),
                    ev.keystroke.modifiers.control,
                    ev.keystroke.modifiers.alt,
                    ev.keystroke.modifiers.platform,
                )
            {
                if is_ipc_connected() {
                    // 仅取消在途查询与通知窗口隐藏，绝不终止索引服务（严格遵守 DEMAND_START 常驻契约）
                    call_rpc("search", "search.windowHidden", json!({}), |_| {});
                }
                window.remove_window();
                cx.stop_propagation();
            }
        }));
        subs.push(cx.subscribe_in(&query_input, window, |this, state, ev: &InputEvent, _, cx| {
            match ev {
                InputEvent::Change => {
                    let next = state.read(cx).value().to_string();
                    if next != this.query {
                        this.query = next;
                        this.trigger_search(cx);
                    }
                }
                InputEvent::PressEnter { .. } => {
                    this.open_selected(false, cx);
                }
                _ => {}
            }
        }));

        // 首次打开立即聚焦搜索框，用户敲键盘即秒搜
        query_input.update(cx, |st, cx| {
            st.focus(window, cx);
        });

        let mut view = Self {
            dark,
            accent,
            query: init_q,
            search_mode: "name",
            category: "all",
            selected_idx: 0,
            elapsed_ms: 0,
            total_indexed: 0,
            searching: false,
            service_initializing: false,
            query_seq: 0,
            error_banner: None,
            action_notice: None,
            results: Vec::new(),
            pending_ipc_results,
            query_input,
            _subscriptions: subs,
        };
        if is_ipc_connected() {
            // 仅在用户显式呼出搜索窗口时通知后端按需预热搜索服务（严格遵循 DEMAND_START 契约）
            call_rpc("search", "search.windowShown", json!({}), |_| {});
        }
        view.trigger_search(cx);
        view
    }

    pub fn focus_and_apply_query(
        &mut self,
        initial_query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(q) = initial_query {
            if !q.is_empty() {
                self.query = q.clone();
                self.query_input.update(cx, |st, cx| {
                    st.set_value(q, window, cx);
                });
                self.trigger_search(cx);
            }
        }
        self.query_input.update(cx, |st, cx| {
            st.focus(window, cx);
        });
        cx.notify();
    }

    pub fn set_appearance(&mut self, dark: bool, accent: String, window: &mut Window, cx: &mut Context<Self>) {
        self.dark = dark;
        self.accent = accent.clone();
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.notify();
    }

    fn drain_ipc_results(&mut self) -> (bool, bool) {
        if let Ok(mut slot) = self.pending_ipc_results.lock() {
            if let Some(payload) = slot.take() {
                if payload.seq < self.query_seq {
                    return (false, false);
                }
                self.searching = false;
                self.service_initializing = payload.initializing;
                self.results = payload.hits;
                self.elapsed_ms = payload.elapsed_ms;
                if payload.total_indexed > 0 {
                    self.total_indexed = payload.total_indexed;
                }
                self.error_banner = payload.error;
                if self.selected_idx >= self.results.len() {
                    self.selected_idx = 0;
                }
                return (true, payload.initializing);
            }
        }
        (false, false)
    }

    fn trigger_search(&mut self, cx: &mut Context<Self>) {
        let q = self.query.trim().to_string();
        let mode = canonical_backend_search_mode(self.search_mode);
        let cat = self.category;
        self.query_seq = self.query_seq.wrapping_add(1);
        let my_seq = self.query_seq;
        self.action_notice = None;

        if is_ipc_connected() {
            if q.is_empty() {
                self.results.clear();
                self.elapsed_ms = 0;
                self.searching = false;
                self.service_initializing = false;
                self.error_banner = None;
                cx.notify();
                return;
            }
            self.searching = true;
            let slot = self.pending_ipc_results.clone();
            let mut payload = json!({
                "query": q,
                "searchMode": mode,
                "pinyinEnabled": true,
                "limit": 120,
            });
            if query_requests_path_match(&q) {
                payload["matchPath"] = json!(true);
            }
            call_rpc("search", "search.query", payload, move |val| {
                let err = val
                    .get("error")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("搜索引擎提示：{s}"));
                let elapsed_ms = val.get("elapsedMs").and_then(Value::as_u64).unwrap_or(0);
                let total_indexed = val
                    .get("totalIndexed")
                    .or_else(|| val.get("totalFiles"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let initializing = val.get("initializing").and_then(Value::as_bool).unwrap_or(false)
                    || val.get("status").and_then(Value::as_str) == Some("starting");
                let hits: Vec<SearchHit> = val
                    .get("results")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(parse_hit_from_json)
                            .filter(|h| cat == "all" || h.category == cat)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Ok(mut g) = slot.lock() {
                    *g = Some(PendingIpcPayload {
                        seq: my_seq,
                        hits,
                        elapsed_ms,
                        total_indexed,
                        initializing,
                        error: err,
                    });
                }
            });

            // 最长 6 秒动态早退轮询；若索引服务正在冷唤醒 (starting)，自动 500ms 后重查一次
            cx.spawn(async move |this, cx| {
                for _ in 0..150 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(40))
                        .await;
                    let mut done = false;
                    let mut need_retry = false;
                    let ok = this
                        .update(cx, |view, cx| {
                            if view.query_seq != my_seq {
                                done = true;
                                return;
                            }
                            let (got, init_flag) = view.drain_ipc_results();
                            if got {
                                done = true;
                                need_retry = init_flag;
                                cx.notify();
                            }
                        })
                        .is_ok();
                    if !ok || done {
                        if ok && need_retry {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(500))
                                .await;
                            let _ = this.update(cx, |view, cx| {
                                if view.query_seq == my_seq && !view.query.trim().is_empty() {
                                    view.trigger_search(cx);
                                }
                            });
                        }
                        break;
                    }
                }
            })
            .detach();
            cx.notify();
        } else {
            let started = Instant::now();
            self.searching = false;
            self.service_initializing = false;
            self.results = standalone_local_scan(&q, cat, 100);
            self.elapsed_ms = started.elapsed().as_millis() as u64;
            self.error_banner = None;
            self.selected_idx = 0;
            cx.notify();
        }
    }

    fn open_selected(&mut self, reveal_in_folder: bool, cx: &mut Context<Self>) {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Some(hit) = self.results.get(self.selected_idx) else {
            return;
        };
        if reveal_in_folder {
            let _ = std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", hit.path))
                .spawn();
            self.action_notice = Some(format!("已在资源管理器定位：{}", hit.name));
        } else {
            let _ = std::process::Command::new("cmd.exe")
                .args(["/C", "start", "", &hit.path])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
            self.action_notice = Some(format!("已打开：{}", hit.name));
        }
        cx.notify();
    }

    fn copy_selected_path(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(hit.path.clone()));
        self.action_notice = Some("已复制完整路径到剪贴板".into());
        cx.notify();
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if key == "down" {
            if !self.results.is_empty() {
                self.selected_idx = (self.selected_idx + 1).min(self.results.len() - 1);
                cx.notify();
            }
        } else if key == "up" {
            if self.selected_idx > 0 {
                self.selected_idx -= 1;
                cx.notify();
            }
        } else if key == "enter" && ev.keystroke.modifiers.control {
            self.open_selected(true, cx);
        } else if key == "c" && ev.keystroke.modifiers.control && ev.keystroke.modifiers.shift {
            self.copy_selected_path(cx);
        }
    }
}

impl Render for SearchAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 双保险：确保中文 IME 组合上屏时即使某些路径未发 InputEvent::Change 也能 100% 实时触发检索
        let live_input = self.query_input.read(cx).value().to_string();
        if live_input != self.query {
            self.query = live_input;
            self.trigger_search(cx);
        }
        let _ = self.drain_ipc_results();

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let ipc_online = is_ipc_connected();

        let categories: &[(&str, &str)] = &[
            ("all", "全部"),
            ("folder", "文件夹"),
            ("doc", "文档"),
            ("image", "图片"),
            ("code", "代码"),
            ("app", "应用"),
            ("archive", "压缩包"),
            ("video", "视频"),
            ("audio", "音频"),
        ];
        let modes: &[(&str, &str)] = &[
            ("name", "文件名"),
            ("content", "全文内容"),
            ("both", "智能混合"),
        ];
        let selected_hit = self.results.get(self.selected_idx).cloned();

        v_flex()
            .id("search-root")
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .on_key_down(cx.listener(Self::handle_key_down))
            // 1. 极简静谧顶栏：左侧品牌标识 + 右侧分段模式切换与主题切换
            .child(
                TitleBar::new().child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .pr(px(8.0))
                        .child(
                            h_flex()
                                .gap(px(9.0))
                                .items_center()
                                .child(icon_squircle(IconName::Search, pal.accent_hex, pal.dark, 22.0, 12.5))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::BOLD)
                                        .child("Tools3000 全局秒搜"),
                                )
                                .child(if ipc_online {
                                    status_pill(pal.success, "全盘索引在线", pal)
                                } else {
                                    status_pill(pal.warning, "离线预览 · 仅扫常用目录", pal)
                                }),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    h_flex()
                                        .p(px(2.5))
                                        .rounded(px(8.0))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(2.0))
                                        .children(modes.iter().map(|(mid, label)| {
                                            let active = self.search_mode == *mid;
                                            let target = *mid;
                                            Button::new(SharedString::from(format!("mode-{mid}")))
                                                .xsmall()
                                                .when(active, |b| b.primary())
                                                .when(!active, |b| b.ghost())
                                                .label(*label)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.search_mode = target;
                                                    this.trigger_search(cx);
                                                }))
                                        })),
                                )
                                .child(
                                    Button::new("search-toggle-theme")
                                        .ghost()
                                        .xsmall()
                                        .icon(if self.dark { IconName::Sun } else { IconName::Moon })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.set_appearance(!this.dark, this.accent.clone(), window, cx);
                                        })),
                                ),
                        ),
                ),
            )
            // 2. Raycast 级超大浮起命令搜索栏 + 精致分类胶囊
            .child(
                v_flex()
                    .px(px(18.0))
                    .pt(px(14.0))
                    .pb(px(10.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(10.0))
                            .px(px(16.0))
                            .py(px(8.0))
                            .rounded(px(14.0))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.accent_border)
                            .shadow(pill_shadows(pal.dark))
                            .child(Icon::new(IconName::Search).size(px(19.0)).text_color(pal.accent))
                            .child(
                                div().flex_1().child(
                                    Input::new(&self.query_input)
                                        .appearance(false)
                                        .cleanable(true)
                                        .large(),
                                ),
                            )
                            .when(query_requests_path_match(&self.query), |row| {
                                row.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(6.0))
                                        .bg(pal.accent_soft)
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent)
                                        .child("路径模式"),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .children(categories.iter().map(|(cid, label)| {
                                let active = self.category == *cid;
                                let target = *cid;
                                div()
                                    .id(SharedString::from(format!("cat-{cid}")))
                                    .px(px(11.0))
                                    .py(px(4.5))
                                    .rounded(px(99.0))
                                    .cursor_pointer()
                                    .bg(if active { pal.accent } else { pal.surface_bg })
                                    .border_1()
                                    .border_color(if active { pal.accent } else { pal.border_hairline })
                                    .when(active, |el| el.shadow(pill_shadows(pal.dark)))
                                    .hover(|s| {
                                        s.bg(if active { pal.accent_hover } else { pal.surface_hover })
                                    })
                                    .text_size(px(12.0))
                                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                    .text_color(if active { pal.on_accent } else { pal.text_secondary })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.category = target;
                                        this.trigger_search(cx);
                                    }))
                                    .child(*label)
                            })),
                    )
                    .when_some(self.error_banner.clone(), |col, err| {
                        col.child(
                            div()
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(10.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.danger)
                                .text_size(px(12.5))
                                .text_color(pal.danger)
                                .child(err),
                        )
                    }),
            )
            // 3. 左右黄金双栏主舞台（左侧文件结果流 + 右侧 Live Inspector 实时检视器）
            .child(
                h_flex()
                    .flex_1()
                    .px(px(18.0))
                    .pb(px(12.0))
                    .gap(px(12.0))
                    .overflow_hidden()
                    // 左栏：结果列表容器
                    .child(
                        elevated_card(pal)
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .child(
                                v_flex()
                                    .size_full()
                                    .p(px(8.0))
                                    .gap(px(4.0))
                                    .when(self.results.is_empty(), |col| {
                                        let empty_title = if self.service_initializing {
                                            "正在唤醒全盘索引服务，请稍候..."
                                        } else if self.searching {
                                            "正在极速检索..."
                                        } else if self.query.trim().is_empty() && ipc_online {
                                            "输入关键词、拼音或路径即刻秒搜全盘"
                                        } else if !ipc_online {
                                            "离线常用目录未命中（请从 Tools3000.exe 启动以启用全盘百万级 MFT 索引）"
                                        } else {
                                            "未找到匹配的文件或应用，试试切换「智能混合」或精简关键词"
                                        };
                                        col.child(
                                            v_flex()
                                                .flex_1()
                                                .items_center()
                                                .justify_center()
                                                .px(px(24.0))
                                                .gap(px(10.0))
                                                .child(icon_squircle(
                                                    IconName::Search,
                                                    pal.accent_hex,
                                                    pal.dark,
                                                    44.0,
                                                    22.0,
                                                ))
                                                .child(
                                                    div()
                                                        .text_center()
                                                        .text_size(px(13.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(empty_title),
                                                ),
                                        )
                                    })
                                    .children(self.results.iter().enumerate().map(|(idx, hit)| {
                                        let selected = idx == self.selected_idx;
                                        let (ic, tint, _) = visual_for_category(hit.category, pal.dark);
                                        h_flex()
                                            .id(SharedString::from(format!("hit-{idx}")))
                                            .relative()
                                            .px(px(10.0))
                                            .py(px(8.0))
                                            .rounded(px(10.0))
                                            .gap(px(10.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(if selected { pal.accent_soft } else { gpui_kit::transparent_black() })
                                            .border_1()
                                            .border_color(if selected {
                                                pal.accent_border
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .hover(|s| {
                                                s.bg(if selected { pal.accent_soft } else { pal.surface_hover })
                                            })
                                            .on_click(cx.listener(move |this, ev: &gpui_kit::ClickEvent, _, cx| {
                                                this.selected_idx = idx;
                                                if ev.click_count() >= 2 {
                                                    this.open_selected(false, cx);
                                                }
                                                cx.notify();
                                            }))
                                            .when(selected, |row| {
                                                row.child(
                                                    div()
                                                        .absolute()
                                                        .left(px(0.0))
                                                        .top(px(8.0))
                                                        .bottom(px(8.0))
                                                        .w(px(3.0))
                                                        .rounded(px(99.0))
                                                        .bg(pal.accent),
                                                )
                                            })
                                            .child(icon_squircle(ic, tint, pal.dark, 32.0, 16.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .overflow_hidden()
                                                    .gap(px(2.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(13.5))
                                                            .font_weight(if selected {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .text_color(pal.text_primary)
                                                            .truncate()
                                                            .child(hit.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .text_color(pal.text_muted)
                                                            .truncate()
                                                            .child(hit.parent_dir.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(5.0))
                                                    .bg(pal.surface_elevated)
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(format_size(hit.size_bytes, hit.is_dir)),
                                            )
                                    }))
                                    .overflow_y_scrollbar(),
                            ),
                    )
                    // 右栏：Live Inspector 实时文件检视器
                    .child(
                        elevated_card(pal)
                            .w(px(310.0))
                            .h_full()
                            .p(px(16.0))
                            .justify_between()
                            .when_some(selected_hit, |card, hit| {
                                let (ic, tint, cat_zh) = visual_for_category(hit.category, pal.dark);
                                card.child(
                                    v_flex()
                                        .gap(px(14.0))
                                        // 大视觉图标舞台
                                        .child(
                                            v_flex()
                                                .p(px(18.0))
                                                .rounded(px(12.0))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .items_center()
                                                .gap(px(10.0))
                                                .child(icon_squircle(ic, tint, pal.dark, 54.0, 26.0))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_center()
                                                        .text_size(px(14.5))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(pal.text_primary)
                                                        .truncate()
                                                        .child(hit.name.clone()),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap(px(6.0))
                                                        .child(
                                                            div()
                                                                .px(px(8.0))
                                                                .py(px(2.0))
                                                                .rounded(px(99.0))
                                                                .bg(pal.accent_soft)
                                                                .text_size(px(11.5))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.accent)
                                                                .child(hit.ext_label.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(8.0))
                                                                .py(px(2.0))
                                                                .rounded(px(99.0))
                                                                .bg(pal.surface_bg)
                                                                .border_1()
                                                                .border_color(pal.border_hairline)
                                                                .text_size(px(11.5))
                                                                .text_color(pal.text_secondary)
                                                                .child(cat_zh),
                                                        ),
                                                ),
                                        )
                                        // 完整路径与元信息
                                        .child(
                                            v_flex()
                                                .gap(px(8.0))
                                                .child(
                                                    v_flex()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_muted)
                                                                .child("完整路径"),
                                                        )
                                                        .child(
                                                            div()
                                                                .p(px(9.0))
                                                                .rounded(px(8.0))
                                                                .bg(pal.surface_elevated)
                                                                .border_1()
                                                                .border_color(pal.border_hairline)
                                                                .text_size(px(12.0))
                                                                .text_color(pal.text_secondary)
                                                                .child(hit.path.clone()),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap(px(8.0))
                                                        .child(
                                                            v_flex()
                                                                .flex_1()
                                                                .p(px(9.0))
                                                                .rounded(px(8.0))
                                                                .bg(pal.surface_elevated)
                                                                .gap(px(2.0))
                                                                .child(div().text_size(px(11.5)).text_color(pal.text_muted).child("大小"))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(13.0))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(pal.text_primary)
                                                                        .child(format_size(hit.size_bytes, hit.is_dir)),
                                                                ),
                                                        )
                                                        .child(
                                                            v_flex()
                                                                .flex_1()
                                                                .p(px(9.0))
                                                                .rounded(px(8.0))
                                                                .bg(pal.surface_elevated)
                                                                .gap(px(2.0))
                                                                .child(div().text_size(px(11.5)).text_color(pal.text_muted).child("索引来源"))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(13.0))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(pal.text_primary)
                                                                        .child(hit.modified_label.clone()),
                                                                ),
                                                        ),
                                                ),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .gap(px(8.0))
                                        .child(
                                            Button::new("insp-open")
                                                .primary()
                                                .w_full()
                                                .icon(IconName::ExternalLink)
                                                .label("立即打开")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_selected(false, cx);
                                                })),
                                        )
                                        .child(
                                            h_flex()
                                                .gap(px(8.0))
                                                .child(
                                                    Button::new("insp-reveal")
                                                        .outline()
                                                        .small()
                                                        .flex_1()
                                                        .icon(IconName::Folder)
                                                        .label("定位目录")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.open_selected(true, cx);
                                                        })),
                                                )
                                                .child(
                                                    Button::new("insp-copy")
                                                        .outline()
                                                        .small()
                                                        .flex_1()
                                                        .icon(IconName::Copy)
                                                        .label("复制路径")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.copy_selected_path(cx);
                                                        })),
                                                ),
                                        ),
                                )
                            })
                            .when(self.results.is_empty(), |card| {
                                card.items_center().justify_center().child(
                                    div()
                                        .text_center()
                                        .text_size(px(12.5))
                                        .text_color(pal.text_muted)
                                        .child("选中任意检索结果\n即可实时检视路径与快捷动作"),
                                )
                            }),
                    ),
            )
            // 4. 底部极简键盘动作指引条
            .child(
                h_flex()
                    .px(px(18.0))
                    .py(px(9.0))
                    .bg(pal.titlebar_bg)
                    .border_t_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap(px(12.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(if let Some(note) = &self.action_notice {
                                        note.clone()
                                    } else if self.total_indexed > 0 {
                                        format!(
                                            "命中 {} 项 · {} ms · 索引总量 {} 条",
                                            self.results.len(),
                                            self.elapsed_ms,
                                            self.total_indexed
                                        )
                                    } else {
                                        format!("命中 {} 项 · {} ms", self.results.len(), self.elapsed_ms)
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .items_center()
                            .child(
                                h_flex()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(kbd_cap("↑↓", pal))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("选择")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(kbd_cap("Enter", pal))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("打开")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(kbd_cap("Ctrl+Enter", pal))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("定位")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(kbd_cap("Ctrl+Shift+C", pal))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("复制")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(kbd_cap("Esc", pal))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("关闭")),
                            ),
                    ),
            )
            .when(false, |el| {
                let _ = (window, card_shadows(pal.dark));
                el
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_backend_search_mode_never_emits_invalid_filename_token() {
        assert_eq!(canonical_backend_search_mode("name"), "name");
        assert_eq!(canonical_backend_search_mode("filename"), "name");
        assert_eq!(canonical_backend_search_mode("content"), "content");
        assert_eq!(canonical_backend_search_mode("both"), "both");
    }

    #[test]
    fn path_query_tokenizer_splits_backslash_and_whitespace() {
        assert!(query_requests_path_match("建邦\\账号密码"));
        assert!(!query_requests_path_match("建邦 账号密码"));
        assert_eq!(
            tokenize_search_query("建邦\\账号密码"),
            vec!["建邦".to_string(), "账号密码".to_string()]
        );
    }

    #[test]
    fn escape_dismiss_requires_unmodified_escape_key() {
        assert!(should_dismiss_on_escape("escape", false, false, false));
        assert!(should_dismiss_on_escape("Escape", false, false, false));
        assert!(!should_dismiss_on_escape("escape", true, false, false));
        assert!(!should_dismiss_on_escape("escape", false, true, false));
        assert!(!should_dismiss_on_escape("enter", false, false, false));
    }
}
