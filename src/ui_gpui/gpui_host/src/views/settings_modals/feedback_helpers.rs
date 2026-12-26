// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/feedback_helpers.rs — 反馈弹窗协议常量、通道策略与多媒体附件编解码缓存
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(super) const FEEDBACK_MAX_IMAGES: usize = 5;
pub(super) const FEEDBACK_MAX_CLIPS: usize = 1;
pub(super) const FEEDBACK_MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
pub(super) const FEEDBACK_MAX_CLIP_BYTES: usize = 5 * 1024 * 1024;
pub(super) const FEEDBACK_MAX_TOTAL_MEDIA_BYTES: usize = 8 * 1024 * 1024;
pub(super) const FEEDBACK_MAX_IMAGE_DIM: u32 = 8192;
pub(super) const FEEDBACK_MAX_IMAGE_PIXELS: u64 = 33_554_432;
pub(super) const FEEDBACK_MAX_ANIM_DIM: u32 = 4096;
pub(super) const FEEDBACK_MAX_ANIM_PIXELS: u64 = 16_777_216;
const FEEDBACK_MAX_MP4_METADATA_BYTES: u64 = 256 * 1024;
const FEEDBACK_WEBM_TAIL_SCAN_BYTES: usize = 64 * 1024;
const FEEDBACK_MAX_CONTAINER_CHUNKS: usize = 16_384;
pub(super) const FB_SCREENSHOTS_JSON_KEY: &str = "fb_screenshots_json";
pub(super) const FB_CLIP_JSON_KEY: &str = "fb_clip_json";
pub(super) const FEEDBACK_THUMB_CACHE_MAX: usize = 16;
pub(super) const FB_SUBMIT_CHANNEL_KEY: &str = "fb_submit_channel";
pub(super) const FB_CHANNEL_GITHUB: &str = "github";
pub(super) const FB_CHANNEL_RELAY: &str = "relay";
pub(super) const FB_AUTO_OPENED_URL_KEY: &str = "fb_auto_opened_url";
pub(super) const FB_ISSUE_OPENED_KEY: &str = "fb_issue_opened";
pub(super) const FB_EXTRAS_EXPANDED_KEY: &str = "fb_extras_expanded";
pub(super) const FB_LIGHTBOX_INDEX_KEY: &str = "fb_lightbox_index";

/// 校验并解析反馈标题：标题与详细说明至少填写一项；标题留空时自动取详细说明前 36 字作为标题
pub(super) fn resolve_feedback_submission_title(raw_title: &str, desc: &str) -> Result<String, &'static str> {
    let title = raw_title.trim();
    let desc = desc.trim();
    if title.is_empty() && desc.is_empty() {
        return Err("feedback.validation.titleOrDescRequired");
    }
    if title.is_empty() {
        Ok(desc.chars().take(36).collect())
    } else {
        Ok(title.to_string())
    }
}

/// 问题反馈提交双通道枚举（默认推荐免登录加密网关一键直提，可选 GitHub Issue 个人账号发布）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FeedbackSubmitChannel {
    Github,
    Relay,
}

impl FeedbackSubmitChannel {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Github => FB_CHANNEL_GITHUB,
            Self::Relay => FB_CHANNEL_RELAY,
        }
    }
}

/// 反馈表单提交路径规划（由提交通道 + 是否附带日志/多媒体附件决定，驱动主按钮诚实文案）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FeedbackFlowPlan {
    /// GitHub 通道且含日志或附件：2 步（脱敏打包并复制 -> 前往 GitHub 粘贴提交）
    GithubTwoStep,
    /// GitHub 通道且无日志无附件：1 步直达（自动预填并拉起浏览器）
    GithubSingleDirect,
    /// 免登录一键直提：1 步闭环（本地脱敏并经官方网关自动代建公开 Issue）
    RelaySingleStep,
}

impl FeedbackFlowPlan {
    #[cfg(test)]
    pub(super) const fn total_steps(self) -> u8 {
        match self {
            Self::GithubTwoStep => 2,
            Self::GithubSingleDirect | Self::RelaySingleStep => 1,
        }
    }
}

/// 提交进度状态枚举（覆盖表单态、第 2 步待粘贴态、单步直达态与免登录直提完成态）
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FeedbackStepperMode {
    TwoStep { step1_done: bool },
    SingleDirect { completed: bool },
    SingleRelay { completed: bool },
}

pub(super) fn normalize_feedback_channel(raw: Option<&str>) -> FeedbackSubmitChannel {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some(FB_CHANNEL_GITHUB) => FeedbackSubmitChannel::Github,
        _ => FeedbackSubmitChannel::Relay,
    }
}

pub(super) fn resolve_feedback_flow_plan(
    channel: FeedbackSubmitChannel,
    include_logs: bool,
    media_count: usize,
) -> FeedbackFlowPlan {
    match channel {
        FeedbackSubmitChannel::Relay => FeedbackFlowPlan::RelaySingleStep,
        FeedbackSubmitChannel::Github => {
            if include_logs || media_count > 0 {
                FeedbackFlowPlan::GithubTwoStep
            } else {
                FeedbackFlowPlan::GithubSingleDirect
            }
        }
    }
}

#[cfg(test)]
pub(super) fn resolve_feedback_stepper_mode(
    plan: FeedbackFlowPlan,
    result: Option<&Value>,
) -> FeedbackStepperMode {
    if let Some(res) = result {
        let mode = res
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("fallback_local");
        match mode {
            "relay_submitted" => FeedbackStepperMode::SingleRelay { completed: true },
            "github_direct" => FeedbackStepperMode::SingleDirect { completed: true },
            _ => FeedbackStepperMode::TwoStep { step1_done: true },
        }
    } else {
        match plan {
            FeedbackFlowPlan::GithubTwoStep => FeedbackStepperMode::TwoStep { step1_done: false },
            FeedbackFlowPlan::GithubSingleDirect => {
                FeedbackStepperMode::SingleDirect { completed: false }
            }
            FeedbackFlowPlan::RelaySingleStep => {
                FeedbackStepperMode::SingleRelay { completed: false }
            }
        }
    }
}

/// 紧凑 3D PBT 实体键帽（与全局键帽令牌 100% 同源，专用于 `[Ctrl] + [V]` 动作指引行）
pub(super) fn pbt_keycap(label: &str, pal: GpuiPalette) -> Div {
    let top_highlight = if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.11)
    } else {
        hsla(0.0, 0.0, 1.0, 0.96)
    };
    let contact_shadow = hsla(0.0, 0.0, 0.0, if pal.dark { 0.42 } else { 0.08 });
    div()
        .h(px(23.0))
        .min_w(px(26.0))
        .px(px(7.5))
        .pb(px(1.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(pal.keycap_face_bg)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_b(px(2.0))
        .border_color(pal.keycap_border)
        .shadow(vec![
            BoxShadow {
                color: top_highlight,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
            BoxShadow {
                color: pal.keycap_wall_bottom,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: contact_shadow,
                offset: point(px(0.0), px(1.5)),
                blur_radius: px(2.0),
                spread_radius: px(0.0),
                inset: false,
            },
        ])
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.keycap_text)
                .whitespace_nowrap()
                .child(ltr_isolate(label)),
        )
}

/// 绘制高分屏像素对齐虚线边框覆盖层（专用于多媒体拖放托盘空态）
pub(super) fn render_dashed_border_overlay(stroke_color: Hsla) -> impl IntoElement {
    canvas(
        |_bounds, _w, _cx| (),
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            let ox: f32 = bounds.origin.x.into();
            let oy: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w < 16.0 || h < 16.0 {
                return;
            }
            let thickness = 1.25_f32;
            let dash = 6.0_f32;
            let gap = 4.5_f32;
            let step = dash + gap;
            let pad = 6.0_f32;

            // 上下水平虚线
            let mut x = ox + pad;
            let max_x = ox + w - pad;
            while x < max_x {
                let seg_w = (max_x - x).min(dash);
                if seg_w >= 2.0 {
                    window.paint_quad(
                        gpui_kit::fill(
                            Bounds::new(point(px(x), px(oy)), gpui_kit::size(px(seg_w), px(thickness))),
                            stroke_color,
                        )
                        .corner_radii(px(1.0)),
                    );
                    window.paint_quad(
                        gpui_kit::fill(
                            Bounds::new(
                                point(px(x), px(oy + h - thickness)),
                                gpui_kit::size(px(seg_w), px(thickness)),
                            ),
                            stroke_color,
                        )
                        .corner_radii(px(1.0)),
                    );
                }
                x += step;
            }
            // 左右垂直虚线
            let mut y = oy + pad;
            let max_y = oy + h - pad;
            while y < max_y {
                let seg_h = (max_y - y).min(dash);
                if seg_h >= 2.0 {
                    window.paint_quad(
                        gpui_kit::fill(
                            Bounds::new(point(px(ox), px(y)), gpui_kit::size(px(thickness), px(seg_h))),
                            stroke_color,
                        )
                        .corner_radii(px(1.0)),
                    );
                    window.paint_quad(
                        gpui_kit::fill(
                            Bounds::new(
                                point(px(ox + w - thickness), px(y)),
                                gpui_kit::size(px(thickness), px(seg_h)),
                            ),
                            stroke_color,
                        )
                        .corner_radii(px(1.0)),
                    );
                }
                y += step;
            }
        },
    )
    .absolute()
    .inset_0()
}

/// 单条静态截图附件契约（序列化存储于 `fb_screenshots_json`，与 settings_view.rs 100% 兼容）
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FeedbackScreenshotItem {
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) data_uri: String,
}

/// 单条复现短录屏附件契约（支持 GIF / 动图 WebP / MP4 / WebM，独立存储于 `fb_clip_json`，单次最多 1 段）
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FeedbackClipItem {
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) data_uri: String,
    #[serde(default)]
    pub(super) mime_type: String,
    #[serde(default)]
    pub(super) duration_sec: f64,
}

impl FeedbackClipItem {
    pub(super) fn effective_mime(&self) -> &str {
        if !self.mime_type.trim().is_empty() {
            return self.mime_type.as_str();
        }
        detect_mime_from_data_uri(&self.data_uri)
    }

    pub(super) fn format_badge(&self) -> &'static str {
        match self.effective_mime() {
            "image/gif" => "GIF",
            "image/webp" => "WEBP",
            "video/mp4" => "MP4",
            "video/webm" => "WEBM",
            _ => "CLIP",
        }
    }

    pub(super) fn is_previewable_image(&self) -> bool {
        matches!(self.effective_mime(), "image/gif" | "image/webp")
    }
}

pub(super) fn detect_mime_from_data_uri(uri: &str) -> &'static str {
    let head = uri.split_once(";base64,").map(|(h, _)| h).unwrap_or(uri);
    let low = head.to_ascii_lowercase();
    if low.contains("video/mp4") {
        "video/mp4"
    } else if low.contains("video/webm") {
        "video/webm"
    } else if low.contains("image/gif") {
        "image/gif"
    } else if low.contains("image/webp") {
        "image/webp"
    } else if low.contains("image/jpeg") || low.contains("image/jpg") {
        "image/jpeg"
    } else {
        "image/png"
    }
}

pub(super) fn is_clip_mime(mime: &str) -> bool {
    matches!(mime, "image/gif" | "video/mp4" | "video/webm")
}

pub(super) type CachedFeedbackImageEntry = (Arc<Image>, Option<(u32, u32)>);

/// 反馈弹窗缩略图与分辨率有界解码缓存（与全局软件图标缓存物理隔离，关窗即释放，每帧 0 重复 Base64 解码）
pub(super) fn feedback_thumb_cache() -> &'static Mutex<HashMap<u64, Option<CachedFeedbackImageEntry>>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Option<CachedFeedbackImageEntry>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn clear_feedback_thumb_cache() {
    if let Ok(mut guard) = feedback_thumb_cache().lock() {
        guard.clear();
    }
}

pub(super) fn decode_feedback_data_uri_image_with_dims_cached(
    uri: &str,
) -> Option<CachedFeedbackImageEntry> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    trimmed.hash(&mut hasher);
    let key = hasher.finish();
    if let Ok(guard) = feedback_thumb_cache().lock() {
        if let Some(hit) = guard.get(&key) {
            return hit.clone();
        }
    }
    let decoded = decode_feedback_data_uri_image_with_dims(trimmed);
    if let Ok(mut guard) = feedback_thumb_cache().lock() {
        if guard.len() >= FEEDBACK_THUMB_CACHE_MAX {
            guard.clear();
        }
        guard.insert(key, decoded.clone());
    }
    decoded
}

pub(super) fn decode_feedback_data_uri_image_cached(uri: &str) -> Option<Arc<Image>> {
    decode_feedback_data_uri_image_with_dims_cached(uri).map(|(img, _)| img)
}

/// 读取多图反馈附件列表（优先读取 `fb_screenshots_json`，自动向下兼容旧单图 `fb_screenshot_uri`）
pub(super) fn load_feedback_screenshots(ui_strings: &HashMap<String, String>) -> Vec<FeedbackScreenshotItem> {
    if let Some(raw_json) = ui_strings
        .get(FB_SCREENSHOTS_JSON_KEY)
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        if let Ok(parsed) = serde_json::from_str::<Vec<FeedbackScreenshotItem>>(raw_json) {
            return parsed
                .into_iter()
                .filter(|item| !item.data_uri.trim().is_empty())
                .take(FEEDBACK_MAX_IMAGES)
                .collect();
        }
    }
    if let Some(legacy_uri) = ui_strings
        .get("fb_screenshot_uri")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let name = ui_strings
            .get("fb_screenshot_name")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("clipboard-screenshot.png")
            .to_string();
        let size = ui_strings
            .get("fb_screenshot_size")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        return vec![FeedbackScreenshotItem {
            name,
            size,
            data_uri: legacy_uri.to_string(),
        }];
    }
    Vec::new()
}

/// 持久化多图附件到 `fb_screenshots_json`，并同步维护首图兼容键
pub(super) fn save_feedback_screenshots(
    ui_strings: &mut HashMap<String, String>,
    items: &[FeedbackScreenshotItem],
) {
    if items.is_empty() {
        ui_strings.remove(FB_SCREENSHOTS_JSON_KEY);
        ui_strings.remove("fb_screenshot_uri");
        ui_strings.remove("fb_screenshot_name");
        ui_strings.remove("fb_screenshot_size");
        return;
    }
    let bounded: Vec<&FeedbackScreenshotItem> = items.iter().take(FEEDBACK_MAX_IMAGES).collect();
    if let Ok(serialized) = serde_json::to_string(&bounded) {
        ui_strings.insert(FB_SCREENSHOTS_JSON_KEY.into(), serialized);
    }
    if let Some(first) = bounded.first() {
        ui_strings.insert("fb_screenshot_uri".into(), first.data_uri.clone());
        ui_strings.insert("fb_screenshot_name".into(), first.name.clone());
        ui_strings.insert("fb_screenshot_size".into(), first.size.to_string());
    }
}

/// 读取当前附加的复现短录屏（最多 1 段）
pub(super) fn load_feedback_clip(ui_strings: &HashMap<String, String>) -> Option<FeedbackClipItem> {
    let raw = ui_strings
        .get(FB_CLIP_JSON_KEY)
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())?;
    let parsed: FeedbackClipItem = serde_json::from_str(raw).ok()?;
    if parsed.data_uri.trim().is_empty() {
        return None;
    }
    Some(parsed)
}

/// 持久化或清除短录屏附件
pub(super) fn save_feedback_clip(
    ui_strings: &mut HashMap<String, String>,
    clip: Option<&FeedbackClipItem>,
) {
    match clip {
        Some(c) if !c.data_uri.trim().is_empty() => {
            if let Ok(serialized) = serde_json::to_string(c) {
                ui_strings.insert(FB_CLIP_JSON_KEY.into(), serialized);
            }
        }
        _ => {
            ui_strings.remove(FB_CLIP_JSON_KEY);
        }
    }
}

/// 计算当前全部多媒体附件的总原始字节数（图片 + 短录屏）
pub(super) fn total_feedback_media_bytes(
    images: &[FeedbackScreenshotItem],
    clip: Option<&FeedbackClipItem>,
) -> u64 {
    let img_sum: u64 = images.iter().map(|i| i.size).sum();
    img_sum + clip.map(|c| c.size).unwrap_or(0)
}

/// 为重复粘贴/追加的同名附件生成清晰递增序号（如 `clipboard-screenshot-2.png`）
pub(super) fn make_unique_attachment_name(existing: &[FeedbackScreenshotItem], raw_name: &str) -> String {
    let base = raw_name.trim();
    let candidate = if base.is_empty() {
        "clipboard-screenshot.png"
    } else {
        base
    };
    if !existing
        .iter()
        .any(|it| it.name.eq_ignore_ascii_case(candidate))
    {
        return candidate.to_string();
    }
    let (stem, ext) = match candidate.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, Some(e)),
        _ => (candidate, None),
    };
    for idx in 2..=99 {
        let next = match ext {
            Some(e) => format!("{stem}-{idx}.{e}"),
            None => format!("{stem}-{idx}"),
        };
        if !existing.iter().any(|it| it.name.eq_ignore_ascii_case(&next)) {
            return next;
        }
    }
    candidate.to_string()
}

/// 向多图列表追加单张截图（严格执行 5 张上限并返回 `(当前总张数, 最终文件名)`）
pub(super) fn append_feedback_screenshot(
    items: &mut Vec<FeedbackScreenshotItem>,
    raw_name: &str,
    size: u64,
    data_uri: String,
) -> Result<(usize, String), &'static str> {
    if items.len() >= FEEDBACK_MAX_IMAGES {
        return Err("limit_reached");
    }
    let uri = data_uri.trim().to_string();
    if uri.is_empty() {
        return Err("empty");
    }
    let final_name = make_unique_attachment_name(items, raw_name);
    items.push(FeedbackScreenshotItem {
        name: final_name.clone(),
        size,
        data_uri: uri,
    });
    Ok((items.len(), final_name))
}

/// 构造 `feedback.submit` / `feedback.preview` 统一多媒体载荷（5 张截图 + 1 段短录屏，100% 向下兼容）
pub(super) fn build_feedback_media_payload(
    images: &[FeedbackScreenshotItem],
    clip: Option<&FeedbackClipItem>,
) -> (Vec<Value>, String) {
    let mut arr: Vec<Value> = images
        .iter()
        .take(FEEDBACK_MAX_IMAGES)
        .map(|it| {
            json!({
                "name": it.name,
                "fileName": it.name,
                "kind": "image",
                "size": it.size,
                "byteSize": it.size,
                "dataUri": it.data_uri,
            })
        })
        .collect();
    if let Some(c) = clip {
        let mut obj = json!({
            "name": c.name,
            "fileName": c.name,
            "kind": "clip",
            "mimeType": c.effective_mime(),
            "size": c.size,
            "byteSize": c.size,
            "dataUri": c.data_uri,
        });
        if c.duration_sec > 0.0 {
            obj["durationSec"] = json!(c.duration_sec);
        }
        arr.push(obj);
    }
    let first_uri = images
        .first()
        .map(|it| it.data_uri.clone())
        .or_else(|| clip.map(|c| c.data_uri.clone()))
        .unwrap_or_default();
    (arr, first_uri)
}

#[cfg(test)]
pub(super) fn build_feedback_screenshots_payload(items: &[FeedbackScreenshotItem]) -> (Vec<Value>, String) {
    build_feedback_media_payload(items, None)
}

/// 无额外第三方依赖的轻量标准 Base64 编码器
pub(super) fn encode_base64_standard(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 0x3F) as usize] as char } else { '=' });
    }
    out
}

/// 轻量 Base64 解码器（用于在反馈附件区直出原生 GPUI 缩略图预览）
pub(super) fn decode_base64_standard(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() || clean.len() % 4 != 0 {
        return None;
    }
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks_exact(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Some(out)
}

/// 将反馈图片/动图 Data URI 解析为 GPUI Image 对象及像素宽高（视频返回 None，走矢量胶片封面；解码前前置结构与像素炸弹拦截）
pub(super) fn decode_feedback_data_uri_image_with_dims(
    uri: &str,
) -> Option<CachedFeedbackImageEntry> {
    let (header, b64) = uri.split_once(";base64,")?;
    let low = header.to_ascii_lowercase();
    if low.contains("video/") {
        return None;
    }
    let (fmt, mime) = if low.contains("png") {
        (ImageFormat::Png, "image/png")
    } else if low.contains("jpeg") || low.contains("jpg") {
        (ImageFormat::Jpeg, "image/jpeg")
    } else if low.contains("webp") {
        (ImageFormat::Webp, "image/webp")
    } else if low.contains("bmp") {
        (ImageFormat::Bmp, "image/bmp")
    } else if low.contains("gif") {
        (ImageFormat::Gif, "image/gif")
    } else {
        (ImageFormat::Png, "image/png")
    };
    let bytes = decode_base64_standard(b64)?;
    if bytes.is_empty() || bytes.len() > FEEDBACK_MAX_CLIP_BYTES {
        return None;
    }
    if mime == "image/bmp" {
        validate_bmp_dimensions(&bytes).ok()?;
    } else {
        validate_feedback_media_structure(mime, &bytes).ok()?;
    }
    let dims = parse_image_dimensions_from_bytes(mime, &bytes);
    Some((Arc::new(Image::from_bytes(fmt, bytes)), dims))
}

/// 将反馈图片/动图 Data URI 解析为 GPUI Image 缩略图对象（保留原有签名兼容历史单测）
#[cfg(test)]
pub(super) fn decode_feedback_data_uri_image(uri: &str) -> Option<Arc<Image>> {
    decode_feedback_data_uri_image_with_dims(uri).map(|(img, _)| img)
}

/// 检测 WebP 二进制是否为动图（VP8X Animation 位或 ANIM 块）
pub(super) fn is_animated_webp_bytes(bytes: &[u8]) -> bool {
    if bytes.len() < 30 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return false;
    }
    if &bytes[12..16] == b"VP8X" && (bytes[20] & 0x02) != 0 {
        return true;
    }
    let mut offset = 12usize;
    let limit = bytes.len().saturating_sub(8).min(4096);
    while offset <= limit {
        if &bytes[offset..offset + 4] == b"ANIM" {
            return true;
        }
        let sz = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let padded = sz.saturating_add(sz & 1);
        let next = offset.saturating_add(8).saturating_add(padded);
        if next <= offset {
            break;
        }
        offset = next;
    }
    false
}

/// 校验本地文件魔数，与边缘网关与 C++ 打包层保持 100% 同构
pub(super) fn matches_feedback_media_magic(mime: &str, bytes: &[u8]) -> bool {
    match mime {
        "image/png" => bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n",
        "image/jpeg" => bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF,
        "image/webp" => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        "image/gif" => bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a"),
        "video/mp4" => {
            if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
                return false;
            }
            let box_size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
            if box_size == 1 {
                bytes.len() >= 16
            } else {
                box_size == 0 || (box_size >= 8 && box_size <= bytes.len())
            }
        }
        "video/webm" => bytes.len() >= 4 && bytes[0..4] == [0x1A, 0x45, 0xDF, 0xA3],
        _ => false,
    }
}

#[derive(Debug, Clone)]
pub(super) enum FeedbackLoadedMedia {
    Image {
        uri: String,
        name: String,
        size: u64,
    },
    Clip(FeedbackClipItem),
}

/// 从本地路径读取图片或短录屏并编码为 Data URI（支持 PNG/JPG/WebP/GIF/MP4/WebM，单文件 <= 5 MB）
pub(super) fn load_local_media_as_data_uri(path: &Path) -> Result<FeedbackLoadedMedia, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => {
            return Err(i18n::t_or_str(
                "",
                "仅支持 PNG / JPG / WebP 截图，以及 GIF / MP4 / WebM 短录屏",
                "Only PNG, JPG, WebP images and GIF, MP4, WebM short clips are supported",
            ))
        }
    };
    let bytes = std::fs::read(path).map_err(|_| {
        i18n::t_or_str(
            "",
            "无法读取该文件，请检查路径权限",
            "Failed to read the file; please check path permissions",
        )
    })?;
    if bytes.is_empty() {
        return Err(i18n::t_or_str(
            "",
            "所选文件为空，无法附加",
            "Selected file is empty and cannot be attached",
        ));
    }
    let is_clip = is_clip_mime(mime) || (mime == "image/webp" && is_animated_webp_bytes(&bytes));
    let single_limit = if is_clip {
        FEEDBACK_MAX_CLIP_BYTES
    } else {
        FEEDBACK_MAX_IMAGE_BYTES
    };
    if bytes.len() > single_limit {
        return Err(if is_clip {
            i18n::t_or_str(
                "",
                "所选短录屏超过 5 MB 上限，建议压短至 10~15 秒或转为 GIF / WebP 后再粘贴",
                "Selected video/clip exceeds the 5 MB limit; trim it to 10-15s or convert to GIF/WebP first",
            )
        } else {
            i18n::t_or_str(
                "",
                "所选图片超过 5 MB 上限，请压缩或裁剪后再附加",
                "Selected image exceeds the 5 MB limit; please compress or crop it first",
            )
        });
    }
    if !matches_feedback_media_magic(mime, &bytes) {
        return Err(i18n::t_or_str(
            "",
            "文件内容与扩展名不匹配或已损坏，无法附加",
            "File content does not match its format or is corrupted",
        ));
    }
    validate_feedback_media_structure(mime, &bytes)?;
    let default_name = if is_clip { "clip.gif" } else { "attachment.png" };
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(default_name)
        .to_string();
    let sz = bytes.len() as u64;
    let uri = format!("data:{mime};base64,{}", encode_base64_standard(&bytes));
    if is_clip {
        Ok(FeedbackLoadedMedia::Clip(FeedbackClipItem {
            name,
            size: sz,
            data_uri: uri,
            mime_type: mime.to_string(),
            duration_sec: 0.0,
        }))
    } else {
        Ok(FeedbackLoadedMedia::Image { uri, name, size: sz })
    }
}

fn err_media_corrupted() -> String {
    i18n::t_or_str(
        "",
        "文件内容与扩展名不匹配或结构已损坏，无法附加",
        "File content does not match its format or is structurally corrupted",
    )
}

fn err_media_trailing_bytes() -> String {
    i18n::t_or_str(
        "",
        "检测到文件末尾存在异常附加数据（疑似图种或拼接文件），已拒绝加载",
        "Unexpected trailing payload detected after media end marker; file rejected for security",
    )
}

fn err_media_pixel_bomb() -> String {
    i18n::t_or_str(
        "",
        "图片分辨率过大（超出安全上限），已拦截以防止内存溢出",
        "Image dimensions exceed safe limits and were blocked to prevent memory exhaustion",
    )
}

fn err_media_embedded_archive() -> String {
    i18n::t_or_str(
        "",
        "检测到媒体容器元数据中夹带异常压缩包数据，已拒绝加载",
        "Embedded archive signature detected inside media metadata; file rejected for security",
    )
}

fn validate_media_dimensions(width: u32, height: u32, is_animated: bool) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err(err_media_corrupted());
    }
    let max_dim = if is_animated {
        FEEDBACK_MAX_ANIM_DIM
    } else {
        FEEDBACK_MAX_IMAGE_DIM
    };
    let max_pixels = if is_animated {
        FEEDBACK_MAX_ANIM_PIXELS
    } else {
        FEEDBACK_MAX_IMAGE_PIXELS
    };
    let pixels = (width as u64).saturating_mul(height as u64);
    if width > max_dim || height > max_dim || pixels > max_pixels {
        return Err(err_media_pixel_bomb());
    }
    Ok(())
}

fn contains_archive_magic(slice: &[u8]) -> bool {
    if slice.len() < 4 {
        return false;
    }
    slice.windows(4).any(|w| {
        w == b"Rar!" || w == b"PK\x03\x04" || w == [0x37, 0x7A, 0xBC, 0xAF]
    })
}

fn contains_ebml_header_sig(slice: &[u8]) -> bool {
    if slice.len() < 4 {
        return false;
    }
    slice.windows(4).any(|w| w == [0x1A, 0x45, 0xDF, 0xA3])
}

fn validate_bmp_dimensions(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 26 || &bytes[0..2] != b"BM" {
        return Err(err_media_corrupted());
    }
    let width = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs();
    let height = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
    validate_media_dimensions(width, height, false)
}

fn validate_png_structure(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 8 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" {
        return Err(err_media_corrupted());
    }
    let mut offset = 8usize;
    let mut chunk_index = 0usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut is_animated = false;
    let mut has_idat = false;
    let mut saw_iend = false;

    while offset < bytes.len() {
        if chunk_index >= FEEDBACK_MAX_CONTAINER_CHUNKS {
            return Err(err_media_corrupted());
        }
        if offset.checked_add(12).map_or(true, |end| end > bytes.len()) {
            return Err(err_media_corrupted());
        }
        let chunk_len = u32::from_be_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]);
        if chunk_len > 0x7FFF_FFFF {
            return Err(err_media_corrupted());
        }
        let chunk_type = &bytes[offset + 4..offset + 8];
        if !chunk_type.iter().all(|b| b.is_ascii_alphabetic()) {
            return Err(err_media_corrupted());
        }
        let data_off = offset + 8;
        let chunk_end = offset
            .checked_add(12)
            .and_then(|v| v.checked_add(chunk_len as usize))
            .ok_or_else(err_media_corrupted)?;
        if chunk_end > bytes.len() {
            return Err(err_media_corrupted());
        }

        if chunk_index == 0 {
            if chunk_type != b"IHDR" || chunk_len != 13 {
                return Err(err_media_corrupted());
            }
            width = u32::from_be_bytes([
                bytes[data_off],
                bytes[data_off + 1],
                bytes[data_off + 2],
                bytes[data_off + 3],
            ]);
            height = u32::from_be_bytes([
                bytes[data_off + 4],
                bytes[data_off + 5],
                bytes[data_off + 6],
                bytes[data_off + 7],
            ]);
            validate_media_dimensions(width, height, false)?;
        } else if chunk_type == b"IHDR" {
            return Err(err_media_corrupted());
        }

        if chunk_type == b"IDAT" {
            has_idat = true;
        } else if chunk_type == b"acTL" {
            if chunk_len != 8 {
                return Err(err_media_corrupted());
            }
            is_animated = true;
        } else if chunk_type == b"fcTL" && chunk_len != 26 {
            return Err(err_media_corrupted());
        }

        if chunk_type == b"IEND" {
            if chunk_len != 0 {
                return Err(err_media_corrupted());
            }
            if chunk_end != bytes.len() {
                return Err(err_media_trailing_bytes());
            }
            saw_iend = true;
            break;
        }

        offset = chunk_end;
        chunk_index += 1;
    }

    if !saw_iend || !has_idat {
        return Err(err_media_corrupted());
    }
    validate_media_dimensions(width, height, is_animated)
}

fn is_jpeg_sof_marker(marker: u8) -> bool {
    matches!(
        marker,
        0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
    )
}

fn validate_jpeg_structure(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 || bytes[2] != 0xFF {
        return Err(err_media_corrupted());
    }
    let mut offset = 2usize;
    let mut saw_sof = false;
    let mut saw_sos = false;
    let mut saw_eoi = false;
    let mut marker_count = 0usize;

    while offset < bytes.len() {
        if marker_count >= FEEDBACK_MAX_CONTAINER_CHUNKS || bytes[offset] != 0xFF {
            return Err(err_media_corrupted());
        }
        while offset < bytes.len() && bytes[offset] == 0xFF {
            offset += 1;
        }
        if offset >= bytes.len() {
            return Err(err_media_corrupted());
        }
        let marker = bytes[offset];
        offset += 1;
        marker_count += 1;

        if marker == 0x00 || marker == 0xD8 {
            return Err(err_media_corrupted());
        }
        if marker == 0xD9 {
            if offset != bytes.len() {
                return Err(err_media_trailing_bytes());
            }
            saw_eoi = true;
            break;
        }
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }

        if offset.checked_add(2).map_or(true, |end| end > bytes.len()) {
            return Err(err_media_corrupted());
        }
        let seg_len = u16::from_be_bytes([bytes[offset], bytes[offset + 1]]) as usize;
        if seg_len < 2 {
            return Err(err_media_corrupted());
        }
        let seg_end = offset.checked_add(seg_len).ok_or_else(err_media_corrupted)?;
        if seg_end > bytes.len() {
            return Err(err_media_corrupted());
        }

        if is_jpeg_sof_marker(marker) {
            if seg_len < 8 {
                return Err(err_media_corrupted());
            }
            let h = u16::from_be_bytes([bytes[offset + 3], bytes[offset + 4]]) as u32;
            let w = u16::from_be_bytes([bytes[offset + 5], bytes[offset + 6]]) as u32;
            validate_media_dimensions(w, h, false)?;
            saw_sof = true;
        } else if marker == 0xDA {
            if !saw_sof {
                return Err(err_media_corrupted());
            }
            saw_sos = true;
            let mut scan_pos = seg_end;
            let mut entropy_end: Option<usize> = None;
            while scan_pos < bytes.len() {
                if bytes[scan_pos] != 0xFF {
                    scan_pos += 1;
                    continue;
                }
                let ff_start = scan_pos;
                let mut p = scan_pos + 1;
                while p < bytes.len() && bytes[p] == 0xFF {
                    p += 1;
                }
                if p >= bytes.len() {
                    return Err(err_media_corrupted());
                }
                let next_byte = bytes[p];
                if next_byte == 0x00 {
                    if p != ff_start + 1 {
                        return Err(err_media_corrupted());
                    }
                    scan_pos = p + 1;
                    continue;
                }
                if (0xD0..=0xD7).contains(&next_byte) {
                    scan_pos = p + 1;
                    continue;
                }
                entropy_end = Some(ff_start);
                break;
            }
            offset = entropy_end.ok_or_else(err_media_corrupted)?;
            continue;
        }

        offset = seg_end;
    }

    if !saw_sof || !saw_sos || !saw_eoi {
        return Err(err_media_corrupted());
    }
    Ok(())
}

fn validate_webp_structure(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return Err(err_media_corrupted());
    }
    let riff_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if riff_size < 4 {
        return Err(err_media_corrupted());
    }
    let declared_total = riff_size.checked_add(8).ok_or_else(err_media_corrupted)?;
    if declared_total < bytes.len() {
        return Err(err_media_trailing_bytes());
    }
    if declared_total > bytes.len() {
        return Err(err_media_corrupted());
    }

    let mut offset = 12usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut is_animated = false;
    let mut has_image_chunk = false;
    let mut chunk_count = 0usize;

    while offset < bytes.len() {
        if chunk_count >= FEEDBACK_MAX_CONTAINER_CHUNKS
            || offset.checked_add(8).map_or(true, |end| end > bytes.len())
        {
            return Err(err_media_corrupted());
        }
        let fourcc = &bytes[offset..offset + 4];
        if !fourcc.iter().all(|b| (0x20..=0x7E).contains(b)) {
            return Err(err_media_corrupted());
        }
        let chunk_size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let data_off = offset + 8;
        let data_end = data_off.checked_add(chunk_size).ok_or_else(err_media_corrupted)?;
        if data_end > bytes.len() {
            return Err(err_media_corrupted());
        }
        let pad = chunk_size & 1;
        let padded_end = data_end.checked_add(pad).ok_or_else(err_media_corrupted)?;
        let next_offset = if padded_end <= bytes.len() {
            padded_end
        } else if data_end == bytes.len() {
            data_end
        } else {
            return Err(err_media_corrupted());
        };

        if fourcc == b"VP8 " {
            if chunk_size < 10
                || (bytes[data_off] & 0x01) != 0
                || bytes[data_off + 3] != 0x9D
                || bytes[data_off + 4] != 0x01
                || bytes[data_off + 5] != 0x2A
            {
                return Err(err_media_corrupted());
            }
            let w = (u16::from_le_bytes([bytes[data_off + 6], bytes[data_off + 7]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([bytes[data_off + 8], bytes[data_off + 9]]) & 0x3FFF) as u32;
            if width == 0 && height == 0 {
                width = w;
                height = h;
            }
            has_image_chunk = true;
        } else if fourcc == b"VP8L" {
            if chunk_size < 5 || bytes[data_off] != 0x2F {
                return Err(err_media_corrupted());
            }
            let bits = u32::from_le_bytes([
                bytes[data_off + 1],
                bytes[data_off + 2],
                bytes[data_off + 3],
                bytes[data_off + 4],
            ]);
            let w = (bits & 0x3FFF) + 1;
            let h = ((bits >> 14) & 0x3FFF) + 1;
            if width == 0 && height == 0 {
                width = w;
                height = h;
            }
            has_image_chunk = true;
        } else if fourcc == b"VP8X" {
            if chunk_size != 10 || chunk_count != 0 {
                return Err(err_media_corrupted());
            }
            if (bytes[data_off] & 0x02) != 0 {
                is_animated = true;
            }
            width = (bytes[data_off + 4] as u32
                | ((bytes[data_off + 5] as u32) << 8)
                | ((bytes[data_off + 6] as u32) << 16))
                + 1;
            height = (bytes[data_off + 7] as u32
                | ((bytes[data_off + 8] as u32) << 8)
                | ((bytes[data_off + 9] as u32) << 16))
                + 1;
        } else if fourcc == b"ANIM" {
            if chunk_size < 6 {
                return Err(err_media_corrupted());
            }
            is_animated = true;
        } else if fourcc == b"ANMF" {
            if chunk_size < 16 {
                return Err(err_media_corrupted());
            }
            let fw = (bytes[data_off + 6] as u32
                | ((bytes[data_off + 7] as u32) << 8)
                | ((bytes[data_off + 8] as u32) << 16))
                + 1;
            let fh = (bytes[data_off + 9] as u32
                | ((bytes[data_off + 10] as u32) << 8)
                | ((bytes[data_off + 11] as u32) << 16))
                + 1;
            validate_media_dimensions(fw, fh, true)?;
            is_animated = true;
            has_image_chunk = true;
        }

        offset = next_offset;
        chunk_count += 1;
    }

    if !has_image_chunk {
        return Err(err_media_corrupted());
    }
    validate_media_dimensions(width, height, is_animated)
}

fn skip_gif_sub_blocks(bytes: &[u8], start_pos: usize) -> Option<usize> {
    let mut pos = start_pos;
    let mut sub_blocks = 0usize;
    while pos < bytes.len() {
        if sub_blocks >= FEEDBACK_MAX_CONTAINER_CHUNKS {
            return None;
        }
        let len = bytes[pos] as usize;
        pos += 1;
        if len == 0 {
            return Some(pos);
        }
        pos = pos.checked_add(len)?;
        if pos > bytes.len() {
            return None;
        }
        sub_blocks += 1;
    }
    None
}

fn validate_gif_structure(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 13 || (&bytes[0..6] != b"GIF87a" && &bytes[0..6] != b"GIF89a") {
        return Err(err_media_corrupted());
    }
    let width = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
    let height = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
    validate_media_dimensions(width, height, true)?;

    let packed = bytes[10];
    let gct_size = if (packed & 0x80) != 0 {
        3usize * (1usize << ((packed & 0x07) + 1))
    } else {
        0
    };
    let mut offset = 13usize.checked_add(gct_size).ok_or_else(err_media_corrupted)?;
    if offset > bytes.len() {
        return Err(err_media_corrupted());
    }

    let mut has_image = false;
    let mut saw_trailer = false;
    let mut block_count = 0usize;

    while offset < bytes.len() {
        if block_count >= FEEDBACK_MAX_CONTAINER_CHUNKS {
            return Err(err_media_corrupted());
        }
        let introducer = bytes[offset];
        block_count += 1;

        if introducer == 0x3B {
            offset += 1;
            if offset != bytes.len() {
                return Err(err_media_trailing_bytes());
            }
            saw_trailer = true;
            break;
        } else if introducer == 0x2C {
            if offset.checked_add(10).map_or(true, |end| end > bytes.len()) {
                return Err(err_media_corrupted());
            }
            let img_w = u16::from_le_bytes([bytes[offset + 5], bytes[offset + 6]]) as u32;
            let img_h = u16::from_le_bytes([bytes[offset + 7], bytes[offset + 8]]) as u32;
            validate_media_dimensions(img_w, img_h, true)?;
            let img_packed = bytes[offset + 9];
            let lct_size = if (img_packed & 0x80) != 0 {
                3usize * (1usize << ((img_packed & 0x07) + 1))
            } else {
                0
            };
            let lzw_off = offset + 10 + lct_size;
            if lzw_off >= bytes.len() {
                return Err(err_media_corrupted());
            }
            let lzw_min = bytes[lzw_off];
            if !(2..=12).contains(&lzw_min) {
                return Err(err_media_corrupted());
            }
            offset = skip_gif_sub_blocks(bytes, lzw_off + 1).ok_or_else(err_media_corrupted)?;
            has_image = true;
        } else if introducer == 0x21 {
            if offset.checked_add(2).map_or(true, |end| end > bytes.len()) {
                return Err(err_media_corrupted());
            }
            let label = bytes[offset + 1];
            let end_pos = skip_gif_sub_blocks(bytes, offset + 2).ok_or_else(err_media_corrupted)?;
            if label == 0xF9 && (end_pos - offset != 8 || bytes[offset + 2] != 4) {
                return Err(err_media_corrupted());
            }
            offset = end_pos;
        } else {
            return Err(err_media_corrupted());
        }
    }

    if !saw_trailer || !has_image {
        return Err(err_media_corrupted());
    }
    Ok(())
}

fn is_safe_mp4_top_box(box_type: &[u8]) -> bool {
    matches!(
        box_type,
        b"ftyp"
            | b"moov"
            | b"mdat"
            | b"free"
            | b"skip"
            | b"wide"
            | b"meta"
            | b"styp"
            | b"sidx"
            | b"moof"
    )
}

fn validate_mp4_structure(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return Err(err_media_corrupted());
    }
    let mut offset = 0usize;
    let mut box_index = 0usize;
    let mut has_ftyp = false;
    let mut has_moov = false;
    let mut has_mdat = false;
    let mut metadata_bytes = 0u64;

    while offset < bytes.len() {
        let complete = has_ftyp && has_moov && has_mdat;
        if box_index >= FEEDBACK_MAX_CONTAINER_CHUNKS {
            return Err(err_media_corrupted());
        }
        if offset.checked_add(8).map_or(true, |end| end > bytes.len()) {
            return Err(if complete {
                err_media_trailing_bytes()
            } else {
                err_media_corrupted()
            });
        }
        let size32 = u32::from_be_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]);
        let box_type = &bytes[offset + 4..offset + 8];
        if !box_type.iter().all(|b| (0x20..=0x7E).contains(b)) {
            return Err(if complete {
                err_media_trailing_bytes()
            } else {
                err_media_corrupted()
            });
        }
        if box_index == 0 && box_type != b"ftyp" {
            return Err(err_media_corrupted());
        }
        if !is_safe_mp4_top_box(box_type) {
            return Err(if complete {
                err_media_trailing_bytes()
            } else {
                err_media_corrupted()
            });
        }
        if size32 == 0 {
            return Err(err_media_corrupted());
        }
        let (box_size, header_size) = if size32 == 1 {
            if offset.checked_add(16).map_or(true, |end| end > bytes.len()) {
                return Err(if complete {
                    err_media_trailing_bytes()
                } else {
                    err_media_corrupted()
                });
            }
            let sz64 = u64::from_be_bytes([
                bytes[offset + 8],
                bytes[offset + 9],
                bytes[offset + 10],
                bytes[offset + 11],
                bytes[offset + 12],
                bytes[offset + 13],
                bytes[offset + 14],
                bytes[offset + 15],
            ]);
            if sz64 < 16 || sz64 > bytes.len() as u64 {
                return Err(if complete {
                    err_media_trailing_bytes()
                } else {
                    err_media_corrupted()
                });
            }
            (sz64 as usize, 16usize)
        } else {
            if size32 < 8 {
                return Err(if complete {
                    err_media_trailing_bytes()
                } else {
                    err_media_corrupted()
                });
            }
            (size32 as usize, 8usize)
        };
        let box_end = offset.checked_add(box_size).ok_or_else(err_media_corrupted)?;
        if box_end > bytes.len() {
            return Err(if complete {
                err_media_trailing_bytes()
            } else {
                err_media_corrupted()
            });
        }

        match box_type {
            b"ftyp" => has_ftyp = true,
            b"moov" => has_moov = true,
            b"mdat" => has_mdat = true,
            b"free" | b"skip" | b"meta" => {
                metadata_bytes = metadata_bytes.saturating_add(box_size as u64);
                if metadata_bytes > FEEDBACK_MAX_MP4_METADATA_BYTES {
                    return Err(err_media_corrupted());
                }
            }
            _ => {}
        }

        if box_type != b"mdat" && contains_archive_magic(&bytes[offset + header_size..box_end]) {
            return Err(err_media_embedded_archive());
        }

        offset = box_end;
        box_index += 1;
    }

    if !has_ftyp || !has_moov || !has_mdat || offset != bytes.len() {
        return Err(err_media_corrupted());
    }
    Ok(())
}

fn read_ebml_vint_len(first: u8, max_bytes: usize) -> Option<usize> {
    if first == 0 {
        return None;
    }
    for len in 1..=max_bytes {
        if (first & (0x80u8 >> (len - 1))) != 0 {
            return Some(len);
        }
    }
    None
}

fn read_ebml_element_id(bytes: &[u8], pos: usize, end: usize) -> Option<(u32, usize)> {
    if pos >= end {
        return None;
    }
    let len = read_ebml_vint_len(bytes[pos], 4)?;
    let next_pos = pos.checked_add(len)?;
    if next_pos > end {
        return None;
    }
    let mut id = 0u32;
    for b in &bytes[pos..next_pos] {
        id = (id << 8) | (*b as u32);
    }
    Some((id, next_pos))
}

fn read_ebml_data_size(bytes: &[u8], pos: usize, end: usize) -> Option<(Option<u64>, usize)> {
    if pos >= end {
        return None;
    }
    let first = bytes[pos];
    let len = read_ebml_vint_len(first, 8)?;
    let next_pos = pos.checked_add(len)?;
    if next_pos > end {
        return None;
    }
    let first_mask = (0x80u8 >> (len - 1)) - 1;
    let first_val = first & first_mask;
    let mut all_ones = first_val == first_mask;
    let mut value = first_val as u64;
    for &b in &bytes[pos + 1..next_pos] {
        if b != 0xFF {
            all_ones = false;
        }
        value = (value << 8) | (b as u64);
    }
    if all_ones {
        Some((None, next_pos))
    } else {
        Some((Some(value), next_pos))
    }
}

fn is_valid_webm_segment_child(id: u32) -> bool {
    matches!(
        id,
        0x114D_9B74
            | 0x1549_A966
            | 0x1654_AE6B
            | 0x1F43_B675
            | 0x1C53_BB6B
            | 0x1254_C367
            | 0x1043_A770
            | 0x1941_A469
            | 0xEC
            | 0xBF
    )
}

fn validate_webm_structure(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 16 || bytes[0..4] != [0x1A, 0x45, 0xDF, 0xA3] {
        return Err(err_media_corrupted());
    }
    let (ebml_sz_opt, hdr_start) =
        read_ebml_data_size(bytes, 4, bytes.len()).ok_or_else(err_media_corrupted)?;
    let ebml_sz = ebml_sz_opt.ok_or_else(err_media_corrupted)?;
    if ebml_sz == 0 || ebml_sz > bytes.len() as u64 {
        return Err(err_media_corrupted());
    }
    let ebml_end = hdr_start
        .checked_add(ebml_sz as usize)
        .ok_or_else(err_media_corrupted)?;
    if ebml_end > bytes.len() {
        return Err(err_media_corrupted());
    }

    let mut doc_type_is_webm = false;
    let mut hdr_pos = hdr_start;
    let mut hdr_count = 0usize;
    while hdr_pos < ebml_end {
        if hdr_count >= 128 {
            return Err(err_media_corrupted());
        }
        let (id, after_id) =
            read_ebml_element_id(bytes, hdr_pos, ebml_end).ok_or_else(err_media_corrupted)?;
        let (sz_opt, val_start) =
            read_ebml_data_size(bytes, after_id, ebml_end).ok_or_else(err_media_corrupted)?;
        let sz = sz_opt.ok_or_else(err_media_corrupted)?;
        let val_end = val_start
            .checked_add(sz as usize)
            .ok_or_else(err_media_corrupted)?;
        if val_end > ebml_end {
            return Err(err_media_corrupted());
        }
        if id == 0x4282 {
            let mut trimmed_end = val_end;
            while trimmed_end > val_start && bytes[trimmed_end - 1] == 0 {
                trimmed_end -= 1;
            }
            doc_type_is_webm = &bytes[val_start..trimmed_end] == b"webm";
        }
        hdr_pos = val_end;
        hdr_count += 1;
    }
    if !doc_type_is_webm {
        return Err(err_media_corrupted());
    }

    if ebml_end.checked_add(5).map_or(true, |end| end > bytes.len())
        || bytes[ebml_end..ebml_end + 4] != [0x18, 0x53, 0x80, 0x67]
    {
        return Err(err_media_corrupted());
    }
    let (seg_sz_opt, seg_body_start) =
        read_ebml_data_size(bytes, ebml_end + 4, bytes.len()).ok_or_else(err_media_corrupted)?;

    if let Some(seg_sz) = seg_sz_opt {
        if seg_sz == 0 || seg_sz > bytes.len() as u64 {
            return Err(err_media_corrupted());
        }
        let seg_end = seg_body_start
            .checked_add(seg_sz as usize)
            .ok_or_else(err_media_corrupted)?;
        if seg_end > bytes.len() {
            return Err(err_media_corrupted());
        }
        if seg_end < bytes.len() {
            return Err(err_media_trailing_bytes());
        }
        return Ok(());
    }

    if seg_body_start >= bytes.len() {
        return Err(err_media_corrupted());
    }
    let tail_start = bytes
        .len()
        .saturating_sub(FEEDBACK_WEBM_TAIL_SCAN_BYTES)
        .max(seg_body_start);
    if contains_archive_magic(&bytes[tail_start..])
        || contains_ebml_header_sig(&bytes[seg_body_start..])
    {
        return Err(err_media_trailing_bytes());
    }

    let mut cur = seg_body_start;
    let mut children = 0usize;
    while cur < bytes.len() {
        if children >= FEEDBACK_MAX_CONTAINER_CHUNKS {
            return Err(err_media_corrupted());
        }
        let (id, after_id) =
            read_ebml_element_id(bytes, cur, bytes.len()).ok_or_else(err_media_trailing_bytes)?;
        if !is_valid_webm_segment_child(id) {
            return Err(err_media_trailing_bytes());
        }
        let (sz_opt, val_start) =
            read_ebml_data_size(bytes, after_id, bytes.len()).ok_or_else(err_media_corrupted)?;
        match sz_opt {
            None => {
                if id != 0x1F43_B675 {
                    return Err(err_media_corrupted());
                }
                break;
            }
            Some(sz) => {
                if sz > bytes.len() as u64 {
                    return Err(err_media_corrupted());
                }
                let child_end = val_start
                    .checked_add(sz as usize)
                    .ok_or_else(err_media_corrupted)?;
                if child_end > bytes.len() {
                    return Err(err_media_corrupted());
                }
                cur = child_end;
            }
        }
        children += 1;
    }

    Ok(())
}

/// 客户端前置媒体容器结构与像素炸弹守卫（零外部 crate 依赖，与边缘网关 media_security.js 100% 同构）
pub(super) fn validate_feedback_media_structure(mime: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Err(err_media_corrupted());
    }
    match mime {
        "image/png" => validate_png_structure(bytes),
        "image/jpeg" => validate_jpeg_structure(bytes),
        "image/webp" => validate_webp_structure(bytes),
        "image/gif" => validate_gif_structure(bytes),
        "video/mp4" => validate_mp4_structure(bytes),
        "video/webm" => validate_webm_structure(bytes),
        _ => Err(err_media_corrupted()),
    }
}

/// 零像素解码的轻量图片分辨率解析器（支持 PNG / JPEG / WebP / GIF / BMP，供 Lightbox 元数据与等比画框复用）
pub(super) fn parse_image_dimensions_from_bytes(mime: &str, bytes: &[u8]) -> Option<(u32, u32)> {
    match mime {
        "image/png" => {
            if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR"
            {
                return None;
            }
            let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
            let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
            (w > 0 && h > 0).then_some((w, h))
        }
        "image/gif" => {
            if bytes.len() < 10 || (&bytes[0..6] != b"GIF87a" && &bytes[0..6] != b"GIF89a") {
                return None;
            }
            let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
            let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
            (w > 0 && h > 0).then_some((w, h))
        }
        "image/bmp" => {
            if bytes.len() < 26 || &bytes[0..2] != b"BM" {
                return None;
            }
            let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs();
            let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
            (w > 0 && h > 0).then_some((w, h))
        }
        "image/jpeg" => {
            if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
                return None;
            }
            let mut offset = 2usize;
            while offset < bytes.len() {
                if bytes[offset] != 0xFF {
                    break;
                }
                while offset < bytes.len() && bytes[offset] == 0xFF {
                    offset += 1;
                }
                if offset >= bytes.len() {
                    break;
                }
                let marker = bytes[offset];
                offset += 1;
                if marker == 0xD9 || marker == 0xDA {
                    break;
                }
                if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                    continue;
                }
                if offset + 2 > bytes.len() {
                    break;
                }
                let seg_len = u16::from_be_bytes([bytes[offset], bytes[offset + 1]]) as usize;
                if seg_len < 2 || offset + seg_len > bytes.len() {
                    break;
                }
                if is_jpeg_sof_marker(marker) && seg_len >= 8 {
                    let h = u16::from_be_bytes([bytes[offset + 3], bytes[offset + 4]]) as u32;
                    let w = u16::from_be_bytes([bytes[offset + 5], bytes[offset + 6]]) as u32;
                    return (w > 0 && h > 0).then_some((w, h));
                }
                offset += seg_len;
            }
            None
        }
        "image/webp" => {
            if bytes.len() < 20 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
                return None;
            }
            let mut offset = 12usize;
            while offset + 8 <= bytes.len() {
                let fourcc = &bytes[offset..offset + 4];
                let chunk_sz = u32::from_le_bytes([
                    bytes[offset + 4],
                    bytes[offset + 5],
                    bytes[offset + 6],
                    bytes[offset + 7],
                ]) as usize;
                let data_off = offset + 8;
                let data_end = data_off.checked_add(chunk_sz)?;
                if data_end > bytes.len() {
                    break;
                }
                if fourcc == b"VP8X" && chunk_sz >= 10 {
                    let w = (bytes[data_off + 4] as u32
                        | ((bytes[data_off + 5] as u32) << 8)
                        | ((bytes[data_off + 6] as u32) << 16))
                        + 1;
                    let h = (bytes[data_off + 7] as u32
                        | ((bytes[data_off + 8] as u32) << 8)
                        | ((bytes[data_off + 9] as u32) << 16))
                        + 1;
                    return (w > 0 && h > 0).then_some((w, h));
                }
                if fourcc == b"VP8 " && chunk_sz >= 10 {
                    let w = (u16::from_le_bytes([bytes[data_off + 6], bytes[data_off + 7]]) & 0x3FFF)
                        as u32;
                    let h = (u16::from_le_bytes([bytes[data_off + 8], bytes[data_off + 9]]) & 0x3FFF)
                        as u32;
                    return (w > 0 && h > 0).then_some((w, h));
                }
                if fourcc == b"VP8L" && chunk_sz >= 5 && bytes[data_off] == 0x2F {
                    let bits = u32::from_le_bytes([
                        bytes[data_off + 1],
                        bytes[data_off + 2],
                        bytes[data_off + 3],
                        bytes[data_off + 4],
                    ]);
                    let w = (bits & 0x3FFF) + 1;
                    let h = ((bits >> 14) & 0x3FFF) + 1;
                    return (w > 0 && h > 0).then_some((w, h));
                }
                offset = data_end.saturating_add(chunk_sz & 1);
            }
            None
        }
        _ => None,
    }
}

/// 反馈弹窗内可放大预览的图片附件项（自动纳入全部静态截图与 GIF/WebP 动图，自动排除 MP4/WebM 视频）
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FeedbackLightboxItem {
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) data_uri: String,
    pub(super) format_badge: &'static str,
}

fn feedback_image_format_badge(uri: &str) -> &'static str {
    let head = uri.split_once(";base64,").map(|(h, _)| h).unwrap_or(uri);
    let low = head.to_ascii_lowercase();
    if low.contains("jpeg") || low.contains("jpg") {
        "JPG"
    } else if low.contains("webp") {
        "WEBP"
    } else if low.contains("gif") {
        "GIF"
    } else if low.contains("bmp") {
        "BMP"
    } else {
        "PNG"
    }
}

/// 收集当前可进入 Lightbox 大图预览的图片附件有序列表（静态截图优先 0..N，可预览动图附于末尾；视频永不进入）
pub(super) fn collect_feedback_lightbox_items(
    screenshots: &[FeedbackScreenshotItem],
    clip: Option<&FeedbackClipItem>,
) -> Vec<FeedbackLightboxItem> {
    let mut out = Vec::with_capacity(screenshots.len() + usize::from(clip.is_some()));
    for item in screenshots {
        if item.data_uri.trim().is_empty() {
            continue;
        }
        out.push(FeedbackLightboxItem {
            name: item.name.clone(),
            size: item.size,
            data_uri: item.data_uri.clone(),
            format_badge: feedback_image_format_badge(&item.data_uri),
        });
    }
    if let Some(c) = clip {
        if c.is_previewable_image() && !c.data_uri.trim().is_empty() {
            out.push(FeedbackLightboxItem {
                name: c.name.clone(),
                size: c.size,
                data_uri: c.data_uri.clone(),
                format_badge: c.format_badge(),
            });
        }
    }
    out
}

pub(super) fn load_feedback_lightbox_index(ui_strings: &HashMap<String, String>) -> Option<usize> {
    ui_strings
        .get(FB_LIGHTBOX_INDEX_KEY)
        .and_then(|raw| raw.trim().parse::<usize>().ok())
}

pub(super) fn set_feedback_lightbox_index(
    ui_strings: &mut HashMap<String, String>,
    index: Option<usize>,
) {
    match index {
        Some(idx) => {
            ui_strings.insert(FB_LIGHTBOX_INDEX_KEY.into(), idx.to_string());
        }
        None => {
            ui_strings.remove(FB_LIGHTBOX_INDEX_KEY);
        }
    }
}

/// 根据当前图片总数钳制有效的 Lightbox 索引（删图后自动安全收口，列表为空自动返回 None）
pub(super) fn resolve_feedback_lightbox_active_index(
    raw_index: Option<usize>,
    total: usize,
) -> Option<usize> {
    if total == 0 {
        return None;
    }
    raw_index.map(|idx| idx.min(total - 1))
}

/// 在多图 Lightbox 预览中循环步进切换上一张 / 下一张（单图返回 None）
pub(super) fn step_feedback_lightbox_index(
    current: usize,
    total: usize,
    delta: isize,
) -> Option<usize> {
    if total <= 1 {
        return None;
    }
    let cur = current % total;
    let total_i = total as isize;
    let next = ((cur as isize + delta) % total_i + total_i) % total_i;
    Some(next as usize)
}

/// 反馈图片 Lightbox 键盘拦截动作枚举
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FeedbackLightboxKeyAction {
    None,
    Close,
    Prev,
    Next,
}

/// 裁决 Lightbox 预览层打开时的键盘动作：
///   - Esc 永远优先仅关闭 Lightbox（绝不连带关闭整个反馈弹窗）；
///   - 多图时支持左右方向键切换（RTL 布局下自动镜像方向）；单图自动忽略左右键。
pub(super) fn resolve_feedback_lightbox_key_action(
    key: &str,
    lightbox_open: bool,
    total_items: usize,
    rtl: bool,
) -> FeedbackLightboxKeyAction {
    if !lightbox_open {
        return FeedbackLightboxKeyAction::None;
    }
    if key.eq_ignore_ascii_case("escape") {
        return FeedbackLightboxKeyAction::Close;
    }
    if total_items <= 1 {
        return FeedbackLightboxKeyAction::None;
    }
    if key.eq_ignore_ascii_case("left") || key.eq_ignore_ascii_case("arrowleft") {
        return if rtl {
            FeedbackLightboxKeyAction::Next
        } else {
            FeedbackLightboxKeyAction::Prev
        };
    }
    if key.eq_ignore_ascii_case("right") || key.eq_ignore_ascii_case("arrowright") {
        return if rtl {
            FeedbackLightboxKeyAction::Prev
        } else {
            FeedbackLightboxKeyAction::Next
        };
    }
    FeedbackLightboxKeyAction::None
}

/// 计算 Lightbox 中按原图纵横比等比自适应缩放后的精确显示宽高（绝不裁切不变形，最大不超过弹窗安全内框）
pub(super) fn compute_feedback_lightbox_display_size(
    nat_w: u32,
    nat_h: u32,
    max_w: f32,
    max_h: f32,
) -> (f32, f32) {
    let safe_max_w = max_w.max(64.0);
    let safe_max_h = max_h.max(64.0);
    if nat_w == 0 || nat_h == 0 {
        return (safe_max_w, safe_max_h);
    }
    let nw = nat_w as f32;
    let nh = nat_h as f32;
    let fit_scale = (safe_max_w / nw).min(safe_max_h / nh).min(2.0);
    let scale = if fit_scale.is_finite() && fit_scale > 0.0 {
        fit_scale
    } else {
        1.0
    };
    (
        (nw * scale).clamp(1.0, safe_max_w),
        (nh * scale).clamp(1.0, safe_max_h),
    )
}

/// 组装 Lightbox 顶栏的分辨率与文件大小元数据字符串（供 LTR 隔离渲染）
pub(super) fn format_feedback_lightbox_meta(
    dims: Option<(u32, u32)>,
    size_bytes: u64,
    fallback_ready: &str,
) -> String {
    let dim_part = dims.map(|(w, h)| format!("{w} \u{00D7} {h}"));
    let size_part = (size_bytes > 0).then(|| format_bytes_human(size_bytes));
    match (dim_part, size_part) {
        (Some(d), Some(s)) => format!("{d} \u{00B7} {s}"),
        (Some(d), None) => d,
        (None, Some(s)) => s,
        (None, None) => fallback_ready.to_string(),
    }
}
