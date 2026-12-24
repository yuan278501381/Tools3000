// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/feedback_helpers.rs — 反馈弹窗协议常量、通道策略与多媒体附件编解码缓存
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(super) const FEEDBACK_MAX_IMAGES: usize = 5;
pub(super) const FEEDBACK_MAX_CLIPS: usize = 1;
pub(super) const FEEDBACK_MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
pub(super) const FEEDBACK_MAX_CLIP_BYTES: usize = 5 * 1024 * 1024;
pub(super) const FEEDBACK_MAX_TOTAL_MEDIA_BYTES: usize = 8 * 1024 * 1024;
pub(super) const FB_SCREENSHOTS_JSON_KEY: &str = "fb_screenshots_json";
pub(super) const FB_CLIP_JSON_KEY: &str = "fb_clip_json";
pub(super) const FEEDBACK_THUMB_CACHE_MAX: usize = 16;
pub(super) const FB_SUBMIT_CHANNEL_KEY: &str = "fb_submit_channel";
pub(super) const FB_CHANNEL_GITHUB: &str = "github";
pub(super) const FB_CHANNEL_RELAY: &str = "relay";
pub(super) const FB_AUTO_OPENED_URL_KEY: &str = "fb_auto_opened_url";
pub(super) const FB_ISSUE_OPENED_KEY: &str = "fb_issue_opened";
pub(super) const FB_EXTRAS_EXPANDED_KEY: &str = "fb_extras_expanded";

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

/// 反馈弹窗缩略图有界解码缓存（与全局软件图标缓存物理隔离，关窗即释放，每帧 0 重复 Base64 解码）
pub(super) fn feedback_thumb_cache() -> &'static Mutex<HashMap<u64, Option<Arc<Image>>>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Option<Arc<Image>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn clear_feedback_thumb_cache() {
    if let Ok(mut guard) = feedback_thumb_cache().lock() {
        guard.clear();
    }
}

pub(super) fn decode_feedback_data_uri_image_cached(uri: &str) -> Option<Arc<Image>> {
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
    let decoded = decode_feedback_data_uri_image(trimmed);
    if let Ok(mut guard) = feedback_thumb_cache().lock() {
        if guard.len() >= FEEDBACK_THUMB_CACHE_MAX {
            guard.clear();
        }
        guard.insert(key, decoded.clone());
    }
    decoded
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

/// 将反馈图片/动图 Data URI 解析为 GPUI Image 缩略图对象（视频返回 None，走矢量胶片封面）
pub(super) fn decode_feedback_data_uri_image(uri: &str) -> Option<Arc<Image>> {
    let (header, b64) = uri.split_once(";base64,")?;
    let low = header.to_ascii_lowercase();
    if low.contains("video/") {
        return None;
    }
    let fmt = if low.contains("png") {
        ImageFormat::Png
    } else if low.contains("jpeg") || low.contains("jpg") {
        ImageFormat::Jpeg
    } else if low.contains("webp") {
        ImageFormat::Webp
    } else if low.contains("bmp") {
        ImageFormat::Bmp
    } else if low.contains("gif") {
        ImageFormat::Gif
    } else {
        ImageFormat::Png
    };
    let bytes = decode_base64_standard(b64)?;
    if bytes.is_empty() || bytes.len() > FEEDBACK_MAX_CLIP_BYTES {
        return None;
    }
    Some(Arc::new(Image::from_bytes(fmt, bytes)))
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
