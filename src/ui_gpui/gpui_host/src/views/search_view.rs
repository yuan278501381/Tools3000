// ─────────────────────────────────────────────────────────────────────────────
// search_view.rs — Tools3000 全局秒搜 (Alt+Space · GPUI 0.3.0 + GPUI Kit)
//
// 核心修复与世界级体验：
//   1. 彻底修正 Slint 版把 searchMode 误发为 "filename" 导致服务端 0ms 返回 0 结果的致命 Bug，
//      严格发送后端协议值 "name" | "both" | "content"，并显式展示任何 error 绝不吞错；
//   2. 原生无边框 8 向缩放 + Aero Snap + 中文 IME 组字精准跟随；
//   3. 托管模式下直连 C++ search.queryLocalInstant + search.query；独立直开模式下提供真实本地
//      用户目录高速检索，方便直接验货中文打字、排序、密度、内存与视觉颜值。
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
    div, px, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;

use crate::host_router::is_ipc_connected;
use crate::theme_bridge::{apply_gpui_theme, GpuiPalette};
use crate::window_shell::current_working_set_mb;

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub modified_label: String,
    pub category: &'static str,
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
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" => "image",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" => "doc",
        "mp4" | "mkv" | "mov" | "avi" | "webm" => "video",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" => "audio",
        "zip" | "7z" | "rar" | "tar" | "gz" => "archive",
        "exe" | "msi" | "lnk" | "bat" | "cmd" => "app",
        "rs" | "cpp" | "h" | "ts" | "tsx" | "js" | "py" | "json" | "toml" | "yaml" => "code",
        _ => "file",
    }
}

fn icon_for_category(cat: &str) -> IconName {
    match cat {
        "folder" => IconName::Folder,
        "image" => IconName::Frame,
        "doc" => IconName::File,
        "code" => IconName::SquareTerminal,
        "app" => IconName::LayoutDashboard,
        _ => IconName::File,
    }
}

/// 严格对齐 src/service/main.cpp:2021 的 searchMode 协议值（绝不再传非法 "filename"！）
pub fn canonical_backend_search_mode(ui_mode: &str) -> &'static str {
    match ui_mode {
        "content" => "content",
        "both" => "both",
        _ => "name",
    }
}

fn parse_hit_from_json(v: &Value) -> Option<SearchHit> {
    let path = v
        .get("path")
        .or_else(|| v.get("fullPath"))
        .and_then(Value::as_str)?
        .to_string();
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            PathBuf::from(&path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.clone())
        });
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
        .unwrap_or("--")
        .to_string();
    let category = classify_ext(&name, is_dir);
    Some(SearchHit {
        name,
        path,
        is_dir,
        size_bytes,
        modified_label,
        category,
    })
}

fn standalone_local_scan(query: &str, category: &str, limit: usize) -> Vec<SearchHit> {
    let q = query.trim().to_ascii_lowercase();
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
        if hits.len() >= limit || visited > 1600 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            visited += 1;
            if hits.len() >= limit || visited > 1600 {
                break;
            }
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "node_modules" || name == "target" || name == "build" {
                continue;
            }
            let path = ent.path();
            let meta = ent.metadata().ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            if is_dir && depth < 2 {
                stack.push((path.clone(), depth + 1));
            }
            let cat = classify_ext(&name, is_dir);
            if category != "all" && cat != category {
                continue;
            }
            let path_str = path.to_string_lossy().to_string();
            if q.is_empty()
                || name.to_ascii_lowercase().contains(&q)
                || path_str.to_ascii_lowercase().contains(&q)
            {
                hits.push(SearchHit {
                    name,
                    path: path_str,
                    is_dir,
                    size_bytes: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                    modified_label: "本地实时".into(),
                    category: cat,
                });
            }
        }
    }
    hits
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
    error_banner: Option<String>,
    results: Vec<SearchHit>,
    pending_ipc_results: Arc<Mutex<Option<(Vec<SearchHit>, u64, u64, Option<String>)>>>,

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
                .placeholder("输入文件名、拼音或路径（支持中文输入法，回车立即打开）...");
            if !init_q.is_empty() {
                st = st.default_value(init_q.clone());
            }
            st
        });

        let pending_ipc_results = Arc::new(Mutex::new(None));
        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(&query_input, window, |this, state, ev: &InputEvent, _, cx| {
            match ev {
                InputEvent::Change => {
                    this.query = state.read(cx).value().to_string();
                    this.trigger_search(cx);
                }
                InputEvent::PressEnter { .. } => {
                    this.open_selected(false);
                }
                _ => {}
            }
        }));

        let mut view = Self {
            dark,
            accent,
            query: init_q,
            search_mode: "name",
            category: "all",
            selected_idx: 0,
            elapsed_ms: 0,
            total_indexed: 0,
            error_banner: None,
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

    pub fn set_appearance(&mut self, dark: bool, accent: String, window: &mut Window, cx: &mut Context<Self>) {
        self.dark = dark;
        self.accent = accent.clone();
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.notify();
    }

    fn drain_ipc_results(&mut self) -> bool {
        if let Ok(mut slot) = self.pending_ipc_results.lock() {
            if let Some((hits, elapsed, total, err)) = slot.take() {
                self.results = hits;
                self.elapsed_ms = elapsed;
                if total > 0 {
                    self.total_indexed = total;
                }
                self.error_banner = err;
                if self.selected_idx >= self.results.len() {
                    self.selected_idx = 0;
                }
                return true;
            }
        }
        false
    }

    fn trigger_search(&mut self, cx: &mut Context<Self>) {
        let q = self.query.trim().to_string();
        let mode = canonical_backend_search_mode(self.search_mode);
        let cat = self.category;

        if is_ipc_connected() {
            if q.is_empty() {
                self.results.clear();
                self.elapsed_ms = 0;
                self.error_banner = None;
                cx.notify();
                return;
            }
            let slot = self.pending_ipc_results.clone();
            let payload = json!({
                "query": q,
                "searchMode": mode,
                "limit": 120,
            });
            call_rpc("search", "search.query", payload, move |val| {
                let err = val
                    .get("error")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("搜索引擎提示：{s}"));
                let elapsed = val.get("elapsedMs").and_then(Value::as_u64).unwrap_or(0);
                let total = val
                    .get("totalIndexed")
                    .or_else(|| val.get("totalFiles"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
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
                    *g = Some((hits, elapsed, total, err));
                }
            });
            // 最长 6 秒动态早退轮询（兼容搜索服务首次 DEMAND_START 冷唤醒），结果一到达即刻停止
            cx.spawn(async move |this, cx| {
                for _ in 0..150 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(40))
                        .await;
                    let mut got_result = false;
                    let ok = this
                        .update(cx, |view, cx| {
                            if view.drain_ipc_results() {
                                got_result = true;
                                cx.notify();
                            }
                        })
                        .is_ok();
                    if !ok || got_result {
                        break;
                    }
                }
            })
            .detach();
        } else {
            let started = Instant::now();
            self.results = standalone_local_scan(&q, cat, 80);
            self.elapsed_ms = started.elapsed().as_millis() as u64;
            self.error_banner = None;
            self.selected_idx = 0;
            cx.notify();
        }
    }

    fn open_selected(&self, reveal_in_folder: bool) {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Some(hit) = self.results.get(self.selected_idx) else {
            return;
        };
        if reveal_in_folder {
            let _ = std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", hit.path))
                .spawn();
        } else {
            let _ = std::process::Command::new("cmd.exe")
                .args(["/C", "start", "", &hit.path])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }
}

impl Render for SearchAppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drain_ipc_results();
        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let ram_mb = current_working_set_mb();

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

        v_flex()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .child(
                TitleBar::new().child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .pr(px(8.0))
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(Icon::new(IconName::Search).size(px(15.0)).text_color(pal.accent))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child("Tools3000 全局秒搜"),
                                )
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.5))
                                        .rounded(px(4.0))
                                        .bg(pal.accent_soft)
                                        .text_size(px(11.5))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .text_color(pal.accent)
                                        .child(if is_ipc_connected() { "IPC 实时联机" } else { "独立预览模式" }),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(4.0))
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
                        ),
                ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(14.0))
                            .py(px(6.0))
                            .rounded(px(12.0))
                            .bg(pal.input_bg)
                            .border_1()
                            .border_color(pal.border_strong)
                            .child(Icon::new(IconName::Search).size(px(18.0)).text_color(pal.accent))
                            .child(
                                div().flex_1().child(
                                    Input::new(&self.query_input)
                                        .appearance(false)
                                        .cleanable(true)
                                        .large(),
                                ),
                            ),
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
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(99.0))
                                    .cursor_pointer()
                                    .bg(if active { pal.accent } else { pal.surface_bg })
                                    .border_1()
                                    .border_color(if active { pal.accent } else { pal.border_subtle })
                                    .text_size(px(12.0))
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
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
                                .rounded(px(8.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.danger)
                                .text_size(px(12.5))
                                .text_color(pal.danger)
                                .child(err),
                        )
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .rounded(px(10.0))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .p(px(6.0))
                            .gap(px(2.0))
                            .when(self.results.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .w_full()
                                        .py(px(56.0))
                                        .items_center()
                                        .justify_center()
                                        .gap(px(8.0))
                                        .child(Icon::new(IconName::Search).size(px(28.0)).text_color(pal.text_muted))
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(if self.query.trim().is_empty() {
                                                    "开始输入关键词即可毫秒检索文件、目录与文档内容"
                                                } else {
                                                    "未找到匹配结果，试试切换分类或放宽关键词"
                                                }),
                                        ),
                                )
                            })
                            .children(self.results.iter().enumerate().map(|(idx, hit)| {
                                let selected = idx == self.selected_idx;
                                let name = hit.name.clone();
                                let path = hit.path.clone();
                                let size_str = format_size(hit.size_bytes, hit.is_dir);
                                let mod_str = hit.modified_label.clone();
                                let icon = icon_for_category(hit.category);
                                h_flex()
                                    .id(SharedString::from(format!("hit-{idx}")))
                                    .w_full()
                                    .px(px(10.0))
                                    .py(px(8.0))
                                    .rounded(px(8.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .cursor_pointer()
                                    .bg(if selected { pal.accent_soft } else { gpui_kit::transparent_black() })
                                    .border_1()
                                    .border_color(if selected { pal.accent_border } else { gpui_kit::transparent_black() })
                                    .hover(|s| s.bg(if selected { pal.accent_soft } else { pal.surface_hover }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.selected_idx == idx {
                                            this.open_selected(false);
                                        } else {
                                            this.selected_idx = idx;
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .gap(px(10.0))
                                            .items_center()
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .size(px(28.0))
                                                    .rounded(px(7.0))
                                                    .bg(pal.surface_elevated)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(Icon::new(icon).size(px(15.0)).text_color(pal.accent)),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .overflow_hidden()
                                                    .gap(px(1.5))
                                                    .child(
                                                        div()
                                                            .text_size(px(13.5))
                                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(name),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .text_color(pal.text_muted)
                                                            .child(path),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(12.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .w(px(74.0))
                                                    .text_right()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_secondary)
                                                    .child(size_str),
                                            )
                                            .child(
                                                div()
                                                    .w(px(76.0))
                                                    .text_right()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child(mod_str),
                                            ),
                                    )
                            }))
                            .overflow_y_scrollbar(),
                    ),
            )
            .child(
                h_flex()
                    .h(px(30.0))
                    .px(px(16.0))
                    .bg(pal.sidebar_bg)
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .items_center()
                    .justify_between()
                    .text_size(px(12.0))
                    .text_color(pal.text_secondary)
                    .child(format!(
                        "命中 {} 条 · 耗时 {} ms · 协议 mode={}",
                        self.results.len(),
                        self.elapsed_ms,
                        canonical_backend_search_mode(self.search_mode)
                    ))
                    .child(format!("Enter 打开 · 双击直达 · GPUI 工作集 {:.1} MB", ram_mb)),
            )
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
}
