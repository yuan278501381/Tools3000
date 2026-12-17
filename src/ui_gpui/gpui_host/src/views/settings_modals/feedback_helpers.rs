// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/feedback_helpers.rs — 反馈弹窗协议常量、步骤条与多图附件编解码缓存
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(super) const FEEDBACK_MAX_IMAGES: usize = 5;
pub(super) const FEEDBACK_MAX_IMAGE_BYTES: usize = 6 * 1024 * 1024;
pub(super) const FB_SCREENSHOTS_JSON_KEY: &str = "fb_screenshots_json";
pub(super) const FEEDBACK_THUMB_CACHE_MAX: usize = 16;
pub(super) const FB_SUBMIT_CHANNEL_KEY: &str = "fb_submit_channel";
pub(super) const FB_CHANNEL_GITHUB: &str = "github";
pub(super) const FB_CHANNEL_RELAY: &str = "relay";
pub(super) const FB_AUTO_OPENED_URL_KEY: &str = "fb_auto_opened_url";
pub(super) const FB_ISSUE_OPENED_KEY: &str = "fb_issue_opened";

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

/// 问题反馈提交双通道枚举（默认 GitHub Issue 双向沟通，可选免登录加密网关一键直提）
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

/// 反馈表单提交路径规划（由提交通道 + 是否附带日志/截图纯函数决定，驱动步骤条与主按钮诚实文案）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FeedbackFlowPlan {
    /// GitHub 通道且含日志或截图：2 步（脱敏打包并复制 → 前往 GitHub 粘贴提交）
    GithubTwoStep,
    /// GitHub 通道且无日志无截图：1 步直达（自动预填并拉起浏览器）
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

/// 顶部动态进度条状态机（覆盖表单态、第 2 步待粘贴态、单步直达态与免登录直提完成态）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FeedbackStepperMode {
    TwoStep { step1_done: bool },
    SingleDirect { completed: bool },
    SingleRelay { completed: bool },
}

pub(super) fn normalize_feedback_channel(raw: Option<&str>) -> FeedbackSubmitChannel {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some(FB_CHANNEL_RELAY) => FeedbackSubmitChannel::Relay,
        _ => FeedbackSubmitChannel::Github,
    }
}

pub(super) fn resolve_feedback_flow_plan(
    channel: FeedbackSubmitChannel,
    include_logs: bool,
    screenshots_count: usize,
) -> FeedbackFlowPlan {
    match channel {
        FeedbackSubmitChannel::Relay => FeedbackFlowPlan::RelaySingleStep,
        FeedbackSubmitChannel::Github => {
            if include_logs || screenshots_count > 0 {
                FeedbackFlowPlan::GithubTwoStep
            } else {
                FeedbackFlowPlan::GithubSingleDirect
            }
        }
    }
}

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

/// 反馈弹窗顶部动态步骤指示器（2 步精准 Stepper / 单步直达条 / 免登录 1 步直提条）
pub(super) fn render_feedback_stepper(mode: FeedbackStepperMode, pal: GpuiPalette) -> AnyElement {
    let white = Hsla::from(rgb(0xFFFFFF));
    match mode {
        FeedbackStepperMode::TwoStep { step1_done } => {
            let step1_circle = div()
                .size(px(20.0))
                .rounded(px(99.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(if step1_done { pal.success } else { pal.accent })
                .child(if step1_done {
                    lucide_svg("check", 12.0)
                        .text_color(white)
                        .into_any_element()
                } else {
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(white)
                        .child("1")
                        .into_any_element()
                });

            let step2_circle = div()
                .size(px(20.0))
                .rounded(px(99.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(if step1_done {
                    pal.accent
                } else {
                    pal.control_track
                })
                .when(!step1_done, |d| {
                    d.border_1().border_color(pal.border_subtle)
                })
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if step1_done { white } else { pal.text_muted })
                        .child("2"),
                );

            let line_color = if step1_done {
                hex_alpha(0x16A34A, if pal.dark { 0xA8 } else { 0x8A })
            } else {
                pal.border_subtle
            };

            h_dir()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .px(px(11.0))
                .py(px(7.0))
                .rounded(px(R_CONTROL))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(if step1_done {
                    hex_alpha(0x16A34A, if pal.dark { 0x48 } else { 0x30 })
                } else {
                    pal.border_hairline
                })
                .items_center()
                .gap(px(8.0))
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(6.5))
                        .child(step1_circle)
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if step1_done {
                                    pal.success
                                } else {
                                    pal.text_primary
                                })
                                .child(i18n::t_or(
                                    "",
                                    "填写问题与脱敏打包",
                                    "Fill & Sanitize Bundle",
                                )),
                        ),
                )
                .child(
                    h_dir()
                        .flex_1()
                        .min_w(px(16.0))
                        .items_center()
                        .gap(px(3.0))
                        .child(
                            div()
                                .flex_1()
                                .h(px(2.0))
                                .rounded(px(99.0))
                                .bg(line_color),
                        )
                        .child(
                            lucide_svg(icon_chevron_forward(), 13.0).text_color(if step1_done {
                                pal.accent_text
                            } else {
                                pal.text_muted
                            }),
                        ),
                )
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(6.5))
                        .child(step2_circle)
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(if step1_done {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if step1_done {
                                    pal.text_primary
                                } else {
                                    pal.text_muted
                                })
                                .child(i18n::t_or(
                                    "",
                                    "前往 GitHub 粘贴提交",
                                    "Paste & Submit on GitHub",
                                )),
                        ),
                )
                .into_any_element()
        }
        FeedbackStepperMode::SingleDirect { completed } => {
            let bg = if completed {
                hex_alpha(0x16A34A, if pal.dark { 0x22 } else { 0x12 })
            } else {
                pal.accent_soft
            };
            let border = if completed {
                hex_alpha(0x16A34A, if pal.dark { 0x54 } else { 0x38 })
            } else {
                pal.accent_border
            };
            h_dir()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .px(px(11.0))
                .py(px(7.0))
                .rounded(px(R_CONTROL))
                .bg(bg)
                .border_1()
                .border_color(border)
                .items_center()
                .gap(px(7.5))
                .child(
                    div()
                        .size(px(19.0))
                        .rounded(px(99.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if completed { pal.success } else { pal.accent })
                        .child(if completed {
                            lucide_svg("check", 11.5)
                                .text_color(white)
                                .into_any_element()
                        } else {
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(white)
                                .child("1")
                                .into_any_element()
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if completed {
                            pal.success
                        } else {
                            pal.text_primary
                        })
                        .child(if completed {
                            i18n::t_or(
                                "",
                                "单步直达 · 已在浏览器打开预填的 GitHub Issue，直接点击 Submit 即可",
                                "1-Step Direct · Opened prefilled GitHub Issue in browser — just click Submit",
                            )
                        } else {
                            i18n::t_or(
                                "",
                                "单步直达 · 表单内容将自动预填进 GitHub Issue，打开即可提交",
                                "1-Step Direct · Form content auto-prefills a GitHub Issue ready to submit",
                            )
                        }),
                )
                .into_any_element()
        }
        FeedbackStepperMode::SingleRelay { completed } => {
            let bg = if completed {
                hex_alpha(0x16A34A, if pal.dark { 0x22 } else { 0x12 })
            } else {
                pal.accent_soft
            };
            let border = if completed {
                hex_alpha(0x16A34A, if pal.dark { 0x54 } else { 0x38 })
            } else {
                pal.accent_border
            };
            h_dir()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .px(px(11.0))
                .py(px(7.0))
                .rounded(px(R_CONTROL))
                .bg(bg)
                .border_1()
                .border_color(border)
                .items_center()
                .gap(px(7.5))
                .child(
                    div()
                        .size(px(19.0))
                        .rounded(px(99.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if completed { pal.success } else { pal.accent })
                        .child(
                            lucide_svg(if completed { "check" } else { "zap" }, 11.5)
                                .text_color(white),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if completed {
                            pal.success
                        } else {
                            pal.text_primary
                        })
                        .child(if completed {
                            i18n::t_or(
                                "",
                                "1 步直提已完成 · 已通过官方加密网关自动创建公开 Issue",
                                "1-Step Instant Submit Completed · Public issue created via official encrypted relay",
                            )
                        } else {
                            i18n::t_or(
                                "",
                                "1 步直提 · 自动本地脱敏并经官方网关代建公开 Issue，无需登录与手动粘贴",
                                "1-Step Instant Submit · Local redaction & auto-created public issue via official relay — no login or manual paste",
                            )
                        }),
                )
                .into_any_element()
        }
    }
}

/// 单条问题反馈多图附件契约（序列化为 `[{"name":"...","size":123,"dataUri":"data:image/..."}]`）
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FeedbackScreenshotItem {
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) data_uri: String,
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
    // 向下兼容旧版单图状态键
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

/// 构造 `feedback.submit` / `feedback.preview` 请求双轨截图载荷（新 `screenshots` 数组 + 兼容首图 `screenshotDataUri`）
pub(super) fn build_feedback_screenshots_payload(items: &[FeedbackScreenshotItem]) -> (Vec<Value>, String) {
    let arr: Vec<Value> = items
        .iter()
        .take(FEEDBACK_MAX_IMAGES)
        .map(|it| {
            json!({
                "name": it.name,
                "fileName": it.name,
                "size": it.size,
                "byteSize": it.size,
                "dataUri": it.data_uri,
            })
        })
        .collect();
    let first_uri = items
        .first()
        .map(|it| it.data_uri.clone())
        .unwrap_or_default();
    (arr, first_uri)
}

/// 无额外第三方依赖的轻量标准 Base64 编码器（专供本地拖放反馈截图封装 Data URI）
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

/// 将反馈截图 Data URI 实时解析为 GPUI Image 缩略图对象（供附件区高保真预览）
pub(super) fn decode_feedback_data_uri_image(uri: &str) -> Option<Arc<Image>> {
    let (header, b64) = uri.split_once(";base64,")?;
    let fmt = if header.contains("png") {
        ImageFormat::Png
    } else if header.contains("jpeg") || header.contains("jpg") {
        ImageFormat::Jpeg
    } else if header.contains("webp") {
        ImageFormat::Webp
    } else if header.contains("bmp") {
        ImageFormat::Bmp
    } else if header.contains("gif") {
        ImageFormat::Gif
    } else {
        ImageFormat::Png
    };
    let bytes = decode_base64_standard(b64)?;
    if bytes.is_empty() || bytes.len() > FEEDBACK_MAX_IMAGE_BYTES {
        return None;
    }
    Some(Arc::new(Image::from_bytes(fmt, bytes)))
}

/// 从本地路径读取图片并编码为 Data URI（<= 6 MB 安全边界）
pub(super) fn load_local_image_as_data_uri(path: &Path) -> Result<(String, String, u64), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        _ => {
            return Err(i18n::t_or_str(
                "",
                "仅支持 PNG / JPG / WebP / BMP / GIF 格式的图片文件",
                "Only PNG, JPG, WebP, BMP, and GIF image files are supported",
            ))
        }
    };
    let bytes = std::fs::read(path).map_err(|_| {
        i18n::t_or_str(
            "",
            "无法读取该图片文件，请检查路径权限",
            "Failed to read the image file; please check path permissions",
        )
    })?;
    if bytes.is_empty() {
        return Err(i18n::t_or_str("", "图片文件为空，无法附加", "Image file is empty and cannot be attached"));
    }
    if bytes.len() > FEEDBACK_MAX_IMAGE_BYTES {
        return Err(i18n::t_or_str(
            "",
            "所选图片超过 6 MB 上限，请压缩或裁剪后再附加",
            "Selected image exceeds the 6 MB limit; please compress or crop it first",
        ));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment.png")
        .to_string();
    let sz = bytes.len() as u64;
    let uri = format!("data:{mime};base64,{}", encode_base64_standard(&bytes));
    Ok((uri, name, sz))
}

