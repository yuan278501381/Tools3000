// ─────────────────────────────────────────────────────────────────────────────
// quicklook/helpers.rs — QuickLook 工具按钮原语、纯文本/目录回退解析与滑窗节拍纯策略
// ─────────────────────────────────────────────────────────────────────────────

use std::path::Path;
use std::time::Duration;

use gpui_kit::{
    div, px, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _,
};
use gpui_kit::prelude::FluentBuilder as _;

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir};
use crate::theme_bridge::GpuiPalette;
use crate::ui_primitives::{kbd_cap_compact, R_CHIP};
use crate::views::quicklook::types::{FolderChild, QuickLookPayload};

pub(super) const QUICKLOOK_PDF_CACHE_RADIUS: u32 = 2;
pub(super) const QUICKLOOK_POLL_ACTIVE_MS: u64 = 16;
pub(super) const QUICKLOOK_POLL_IDLE_VISIBLE_MS: u64 = 120;
pub(super) const QUICKLOOK_POLL_HIDDEN_MS: u64 = 500;

/// 纯函数：围绕当前激活 PDF 页码计算允许保留的滑窗区间（±2 共 5 页，防百页 PDF 位图无限膨胀）
pub(super) fn should_keep_pdf_cached_page(page_idx: u32, active_page: u32) -> bool {
    page_idx.abs_diff(active_page) <= QUICKLOOK_PDF_CACHE_RADIUS
}

/// 纯函数：根据当前交互活跃度计算后台消息泵自适应休眠周期（彻底消灭 16ms 永久 60Hz 空转）
pub(super) fn compute_quicklook_poll_interval(visible: bool, has_active_work: bool) -> Duration {
    if !visible {
        Duration::from_millis(QUICKLOOK_POLL_HIDDEN_MS)
    } else if has_active_work {
        Duration::from_millis(QUICKLOOK_POLL_ACTIVE_MS)
    } else {
        Duration::from_millis(QUICKLOOK_POLL_IDLE_VISIBLE_MS)
    }
}

pub(super) fn ql_icon_btn(
    id: &'static str,
    icon_name: &'static str,
    active: bool,
    pal: GpuiPalette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .relative()
        .size(px(26.0))
        .flex_shrink_0()
        .rounded(px(R_CHIP))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(if active { pal.accent_soft } else { gpui_kit::transparent_black() })
        .border_1()
        .border_color(if active { pal.accent } else { gpui_kit::transparent_black() })
        .hover(move |s| s.bg(if active { pal.accent_soft } else { pal.wash_strong }))
        .child(lucide_svg(icon_name, 13.5).text_color(if active {
            pal.accent_text
        } else {
            pal.text_secondary
        }))
        // 开启态底部 2px 主题强调亮条，确保「自动换行 / 行号 / 置顶」等开关状态一眼高对比可辨
        .when(active, |d| {
            d.child(
                div()
                    .absolute()
                    .bottom(px(1.5))
                    .left(px(6.0))
                    .right(px(6.0))
                    .h(px(2.0))
                    .rounded(px(99.0))
                    .bg(pal.accent),
            )
        })
}

pub(super) fn ql_tool_pill(
    id: &'static str,
    icon_name: &'static str,
    label: impl Into<SharedString>,
    active: bool,
    pal: GpuiPalette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    h_dir()
        .id(id)
        .flex_shrink_0()
        .h(px(26.0))
        .px(px(8.0))
        .gap(px(4.5))
        .rounded(px(R_CHIP))
        .items_center()
        .cursor_pointer()
        .bg(if active { pal.accent_soft } else { pal.surface_bg })
        .border_1()
        .border_color(if active { pal.accent_border } else { pal.border_subtle })
        .hover(|s| s.bg(pal.wash_strong))
        .child(
            lucide_svg(icon_name, 12.5)
                .flex_shrink_0()
                .text_color(if active {
                    pal.accent_text
                } else {
                    pal.text_secondary
                }),
        )
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active { pal.accent_text } else { pal.text_primary })
                .whitespace_nowrap()
                .child(label.into()),
        )
}

pub(super) fn footer_key_hint(
    key: &str,
    label: impl Into<SharedString>,
    pal: GpuiPalette,
) -> impl IntoElement {
    h_dir()
        .gap(px(4.0))
        .items_center()
        .child(kbd_cap_compact(key, pal))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .text_color(pal.text_muted)
                .whitespace_nowrap()
                .child(label.into()),
        )
}

pub(super) fn strip_html_tags_readable(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn resolve_local_sibling(base_path: &str, delta: i32) -> Option<String> {
    let p = Path::new(base_path);
    let parent = p.parent()?;
    let mut entries: Vec<String> = std::fs::read_dir(parent)
        .ok()?
        .filter_map(|e| e.ok().map(|x| x.path().to_string_lossy().to_string()))
        .collect();
    entries.sort_by_key(|s| s.to_lowercase());
    let idx = entries.iter().position(|x| x.eq_ignore_ascii_case(base_path))?;
    let next = ((idx as isize + delta as isize).rem_euclid(entries.len() as isize)) as usize;
    entries.get(next).cloned()
}

/// 独立脱机模式下的本地直接预览回退（支持命令行 `--quicklook <path>` 单独验证！）
pub(super) fn build_offline_fallback_payload(path: &str) -> QuickLookPayload {
    let p = Path::new(path);
    let Ok(meta) = std::fs::metadata(p) else {
        return QuickLookPayload {
            exists: false,
            path: path.to_string(),
            error: "file_not_found".into(),
            ..Default::default()
        };
    };
    let is_dir = meta.is_dir();
    let name = p.file_name().and_then(|s| s.to_str()).unwrap_or(path).to_string();
    let ext = if is_dir {
        String::new()
    } else {
        p.extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default()
    };
    let size = if is_dir { 0 } else { meta.len() };
    let file_type = if is_dir {
        "folder"
    } else if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" | "tif" | "tiff") {
        "image"
    } else if matches!(ext.as_str(), "md" | "markdown") {
        "markdown"
    } else if matches!(ext.as_str(), "csv" | "tsv") {
        "csv"
    } else if matches!(ext.as_str(), "html" | "htm") {
        "html"
    } else if matches!(ext.as_str(), "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac") {
        "audio"
    } else if matches!(ext.as_str(), "mp4" | "mkv" | "mov" | "avi" | "webm") {
        "video"
    } else if ext == "pdf" {
        "pdf"
    } else {
        "code"
    }
    .to_string();

    let mut payload = QuickLookPayload {
        exists: true,
        loading: false,
        path: path.to_string(),
        name,
        extension: ext,
        file_type: file_type.clone(),
        is_directory: is_dir,
        size,
        formatted_size: if is_dir {
            i18n::tr_zh_str("文件夹")
        } else {
            format!("{size} B")
        },
        modified: "-".into(),
        ..Default::default()
    };

    if is_dir {
        if let Ok(rd) = std::fs::read_dir(p) {
            for ent in rd.flatten().take(500) {
                let is_d = ent.file_type().map(|t| t.is_dir()).unwrap_or(false);
                let sz = if is_d { 0 } else { ent.metadata().map(|m| m.len()).unwrap_or(0) };
                if is_d {
                    payload.folder_total_dirs += 1;
                } else {
                    payload.folder_total_files += 1;
                }
                payload.folder_children.push(FolderChild {
                    name: ent.file_name().to_string_lossy().to_string(),
                    path: ent.path().to_string_lossy().to_string(),
                    is_directory: is_d,
                    extension: String::new(),
                    size: sz,
                    formatted_size: if is_d { "-".into() } else { format!("{sz} B") },
                    modified: "-".into(),
                });
            }
        }
    } else if matches!(file_type.as_str(), "code" | "markdown" | "csv" | "html") {
        if let Ok(raw) = std::fs::read(p) {
            let take = raw.len().min(262144);
            if let Ok(txt) = std::str::from_utf8(&raw[..take]) {
                payload.encoding = "UTF-8".into();
                payload.content = txt.to_string();
                payload.truncated = raw.len() > take;
            } else {
                payload.file_type = "binary".into();
            }
        }
    }

    payload
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_sliding_window_keeps_active_page_plus_minus_two() {
        assert!(!should_keep_pdf_cached_page(0, 5));
        assert!(!should_keep_pdf_cached_page(2, 5));
        assert!(should_keep_pdf_cached_page(3, 5));
        assert!(should_keep_pdf_cached_page(5, 5));
        assert!(should_keep_pdf_cached_page(7, 5));
        assert!(!should_keep_pdf_cached_page(8, 5));
        assert!(should_keep_pdf_cached_page(0, 0));
        assert!(should_keep_pdf_cached_page(2, 0));
        assert!(!should_keep_pdf_cached_page(3, 0));
    }

    #[test]
    fn quicklook_poll_interval_scales_down_when_idle_or_hidden() {
        assert_eq!(
            compute_quicklook_poll_interval(true, true),
            Duration::from_millis(QUICKLOOK_POLL_ACTIVE_MS)
        );
        assert_eq!(
            compute_quicklook_poll_interval(true, false),
            Duration::from_millis(QUICKLOOK_POLL_IDLE_VISIBLE_MS)
        );
        assert_eq!(
            compute_quicklook_poll_interval(false, true),
            Duration::from_millis(QUICKLOOK_POLL_HIDDEN_MS)
        );
        assert_eq!(
            compute_quicklook_poll_interval(false, false),
            Duration::from_millis(QUICKLOOK_POLL_HIDDEN_MS)
        );
    }
}
