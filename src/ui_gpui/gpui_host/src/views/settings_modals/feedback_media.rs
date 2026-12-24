// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/feedback_media.rs — 反馈多媒体附件处理（拖放 / 选文件 / 剪贴板）与托盘 UI
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    /// 统一处理拖入反馈弹窗的本地截图与短录屏路径（原生 OLE on_drop 与管理员 UIPI 穿透桥共享 SSOT）
    pub(in crate::views::settings_view) fn handle_feedback_dropped_paths(
        &mut self,
        dropped: &[std::path::PathBuf],
        cx: &mut Context<Self>,
    ) {
        if dropped.is_empty() {
            return;
        }
        let mut items = load_feedback_screenshots(&self.ui_strings);
        let mut clip = load_feedback_clip(&self.ui_strings);
        let mut added_images = 0usize;
        let mut added_clip_name: Option<String> = None;
        let mut replaced_clip = false;
        let mut last_img_idx = items.len();
        let mut last_img_name = String::new();
        let mut skipped_limit = 0usize;
        let mut skipped_total_budget = 0usize;
        let mut last_err: Option<String> = None;

        for path in dropped {
            match load_local_media_as_data_uri(path) {
                Ok(FeedbackLoadedMedia::Image { uri, name, size }) => {
                    if items.len() >= FEEDBACK_MAX_IMAGES {
                        skipped_limit += 1;
                        continue;
                    }
                    let next_total = total_feedback_media_bytes(&items, clip.as_ref())
                        .saturating_add(size);
                    if next_total > FEEDBACK_MAX_TOTAL_MEDIA_BYTES as u64 {
                        skipped_total_budget += 1;
                        continue;
                    }
                    if let Ok((idx, final_name)) =
                        append_feedback_screenshot(&mut items, &name, size, uri)
                    {
                        added_images += 1;
                        last_img_idx = idx;
                        last_img_name = final_name;
                    }
                }
                Ok(FeedbackLoadedMedia::Clip(new_clip)) => {
                    if added_clip_name.is_some() {
                        skipped_limit += 1;
                        continue;
                    }
                    let img_bytes: u64 = items.iter().map(|i| i.size).sum();
                    if img_bytes.saturating_add(new_clip.size)
                        > FEEDBACK_MAX_TOTAL_MEDIA_BYTES as u64
                    {
                        skipped_total_budget += 1;
                        continue;
                    }
                    replaced_clip = clip.is_some();
                    added_clip_name = Some(new_clip.name.clone());
                    clip = Some(new_clip);
                }
                Err(err_msg) => {
                    last_err = Some(err_msg);
                }
            }
        }

        if added_images > 0 || added_clip_name.is_some() {
            save_feedback_screenshots(&mut self.ui_strings, &items);
            save_feedback_clip(&mut self.ui_strings, clip.as_ref());
            self.ui_strings.remove("fb_error");

            let msg = if let Some(clip_name) = added_clip_name {
                if added_images > 0 {
                    fmt_bilingual(
                        "已添加 {{imgs}} 张截图与短录屏 ({{clip}})",
                        "Added {{imgs}} screenshot(s) and short clip ({{clip}})",
                        &[
                            ("imgs", &added_images.to_string()),
                            ("clip", &clip_name),
                        ],
                    )
                } else if replaced_clip {
                    fmt_bilingual(
                        "已替换为新短录屏 ({{clip}})",
                        "Replaced short clip with ({{clip}})",
                        &[("clip", &clip_name)],
                    )
                } else {
                    fmt_bilingual(
                        "已添加短录屏 ({{clip}})",
                        "Added short clip ({{clip}})",
                        &[("clip", &clip_name)],
                    )
                }
            } else if added_images == 1
                && skipped_limit == 0
                && skipped_total_budget == 0
                && last_err.is_none()
            {
                fmt_bilingual(
                    "已添加第 {{index}} 张截图 ({{name}})",
                    "Added screenshot #{{index}} ({{name}})",
                    &[
                        ("index", &last_img_idx.to_string()),
                        ("name", &last_img_name),
                    ],
                )
            } else if skipped_total_budget > 0 {
                fmt_bilingual(
                    "已添加 {{added}} 张截图（部分文件因超出 8 MB 总附件上限已略过）",
                    "Added {{added}} screenshot(s) (some skipped due to the 8 MB total media limit)",
                    &[("added", &added_images.to_string())],
                )
            } else if skipped_limit > 0 || last_err.is_some() {
                fmt_bilingual(
                    "已添加 {{added}} 张截图（当前 {{total}} / 5 张，部分文件因超限或格式不支持已略过）",
                    "Added {{added}} screenshot(s) ({{total}} / 5 total; some files were skipped due to limits or unsupported format)",
                    &[
                        ("added", &added_images.to_string()),
                        ("total", &items.len().to_string()),
                    ],
                )
            } else {
                fmt_bilingual(
                    "已添加 {{added}} 张截图（当前共 {{total}} / 5 张，最新：{{name}}）",
                    "Added {{added}} screenshot(s) ({{total}} / 5 total; latest: {{name}})",
                    &[
                        ("added", &added_images.to_string()),
                        ("total", &items.len().to_string()),
                        ("name", &last_img_name),
                    ],
                )
            };
            self.toast_text = Some((msg, false));
        } else if skipped_total_budget > 0 {
            let msg = i18n::t_or_str(
                "",
                "附件总体积超过 8 MB 上限，请先移除部分截图或压短录屏后再添加",
                "Total attachment size exceeds the 8 MB limit; remove a screenshot or shorten the clip first",
            );
            self.ui_strings.insert("fb_error".into(), msg.clone());
            self.toast_text = Some((msg, true));
        } else if skipped_limit > 0 {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "已达附件数量上限（最多 5 张截图 + 1 段短录屏），请先移除不需要的文件",
                    "Attachment limit reached (max 5 screenshots + 1 short clip); remove one first",
                ),
                true,
            ));
        } else if let Some(err_msg) = last_err {
            self.ui_strings.insert("fb_error".into(), err_msg.clone());
            self.toast_text = Some((err_msg, true));
        }
        cx.notify();
    }

    /// 消费异步剪贴板读图/读文件回包（支持 CF_BITMAP 截图与 CF_HDROP 复制的图片/MP4/GIF/WebM）
    pub(super) fn consume_feedback_clipboard_result(&mut self) {
        let Some(res) = self.domains.remove("__fb_clip_img") else {
            return;
        };
        let too_large = res.get("tooLarge").and_then(Value::as_bool).unwrap_or(false);
        let ok = res.get("ok").and_then(Value::as_bool).unwrap_or(false);
        let res_kind = res
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if too_large {
            let msg = if res_kind == "clip" {
                i18n::t_or_str(
                    "",
                    "剪贴板中的短录屏超过 5 MB 上限，建议压短至 10~15 秒或转为 GIF / WebP 后再粘贴",
                    "Clipboard video/clip exceeds the 5 MB limit; trim to 10-15s or convert to GIF/WebP first",
                )
            } else {
                i18n::t_or_str(
                    "",
                    "剪贴板图片超过 5 MB 上限，请先压缩或裁剪后再附加",
                    "Clipboard image exceeds the 5 MB limit; please compress or crop it first",
                )
            };
            self.ui_strings.insert("fb_error".into(), msg.clone());
            self.toast_text = Some((msg, true));
        } else if ok {
            if let Some(uri) = res
                .get("dataUri")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let mime = res
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| detect_mime_from_data_uri(uri));
                let is_clip = res_kind == "clip" || is_clip_mime(mime);
                let fname = res
                    .get("fileName")
                    .or_else(|| res.get("name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(if is_clip {
                        "clipboard-clip.mp4"
                    } else {
                        "clipboard-screenshot.png"
                    });
                let sz = res
                    .get("byteSize")
                    .or_else(|| res.get("size"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let mut items = load_feedback_screenshots(&self.ui_strings);
                let cur_clip = load_feedback_clip(&self.ui_strings);

                if is_clip {
                    let img_bytes: u64 = items.iter().map(|i| i.size).sum();
                    if img_bytes.saturating_add(sz) > FEEDBACK_MAX_TOTAL_MEDIA_BYTES as u64 {
                        let msg = i18n::t_or_str(
                            "",
                            "附件总体积超过 8 MB 上限，请先移除部分截图或压短录屏后再粘贴",
                            "Total attachment size exceeds the 8 MB limit; remove a screenshot or shorten the clip first",
                        );
                        self.ui_strings.insert("fb_error".into(), msg.clone());
                        self.toast_text = Some((msg, true));
                    } else {
                        let replaced = cur_clip.is_some();
                        let new_clip = FeedbackClipItem {
                            name: fname.to_string(),
                            size: sz,
                            data_uri: uri.to_string(),
                            mime_type: mime.to_string(),
                            duration_sec: 0.0,
                        };
                        save_feedback_clip(&mut self.ui_strings, Some(&new_clip));
                        self.ui_strings.remove("fb_error");
                        self.toast_text = Some((
                            if replaced {
                                fmt_bilingual(
                                    "已从剪贴板替换短录屏 ({{name}})",
                                    "Replaced short clip from clipboard ({{name}})",
                                    &[("name", fname)],
                                )
                            } else {
                                fmt_bilingual(
                                    "已从剪贴板贴入短录屏 ({{name}})",
                                    "Pasted short clip from clipboard ({{name}})",
                                    &[("name", fname)],
                                )
                            },
                            false,
                        ));
                    }
                } else if total_feedback_media_bytes(&items, cur_clip.as_ref())
                    .saturating_add(sz)
                    > FEEDBACK_MAX_TOTAL_MEDIA_BYTES as u64
                {
                    let msg = i18n::t_or_str(
                        "",
                        "附件总体积超过 8 MB 上限，请先移除部分附件后再粘贴",
                        "Total attachment size exceeds the 8 MB limit; remove an attachment first",
                    );
                    self.ui_strings.insert("fb_error".into(), msg.clone());
                    self.toast_text = Some((msg, true));
                } else {
                    match append_feedback_screenshot(&mut items, fname, sz, uri.to_string()) {
                        Ok((idx_1based, final_name)) => {
                            save_feedback_screenshots(&mut self.ui_strings, &items);
                            self.ui_strings.remove("fb_error");
                            self.toast_text = Some((
                                fmt_bilingual(
                                    "已添加第 {{index}} 张截图 ({{name}})",
                                    "Added screenshot #{{index}} ({{name}})",
                                    &[
                                        ("index", &idx_1based.to_string()),
                                        ("name", &final_name),
                                    ],
                                ),
                                false,
                            ));
                        }
                        Err("limit_reached") => {
                            self.toast_text = Some((
                                i18n::t_or_str(
                                    "",
                                    "已附满 5 张截图，请先移除不需要的图片后再添加",
                                    "Maximum of 5 screenshots reached; remove one before adding another",
                                ),
                                true,
                            ));
                        }
                        Err(_) => {
                            self.toast_text = Some((
                                i18n::t_or_str(
                                    "",
                                    "当前剪贴板中没有可用图片或录屏文件",
                                    "No image or clip file available in clipboard",
                                ),
                                true,
                            ));
                        }
                    }
                }
            } else {
                self.toast_text = Some((
                    i18n::t_or_str(
                        "",
                        "当前剪贴板中没有可用图片或录屏文件",
                        "No image or clip file available in clipboard",
                    ),
                    true,
                ));
            }
        } else {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "剪贴板中未检测到截图或录屏文件，请先截图或复制图片 / MP4 / GIF 文件",
                    "No screenshot or clip file detected in clipboard; capture a screenshot or copy an image / MP4 / GIF file first",
                ),
                true,
            ));
        }
    }

    /// 消费异步本地媒体多选回包（feedback.pickMediaFiles / feedback.pickImageFiles）
    pub(super) fn consume_feedback_pick_result(&mut self) {
        let Some(res) = self.domains.remove("__fb_pick_imgs") else {
            return;
        };
        let cancelled = res.get("cancelled").and_then(Value::as_bool).unwrap_or(false);
        if cancelled {
            return;
        }

        struct PickBatchAcc {
            items: Vec<FeedbackScreenshotItem>,
            clip: Option<FeedbackClipItem>,
            added_images: usize,
            added_clip_name: Option<String>,
            last_added_idx: usize,
            last_added_name: String,
            skipped_limit: usize,
            skipped_too_large: usize,
            skipped_total_budget: usize,
            last_err: Option<String>,
        }
        impl PickBatchAcc {
            fn push_uri(&mut self, raw_name: &str, sz: u64, kind_hint: &str, uri: String) {
                let mime = detect_mime_from_data_uri(&uri);
                let is_clip = kind_hint.eq_ignore_ascii_case("clip") || is_clip_mime(mime);
                if is_clip {
                    if sz as usize > FEEDBACK_MAX_CLIP_BYTES {
                        self.skipped_too_large += 1;
                        return;
                    }
                    if self.added_clip_name.is_some() {
                        self.skipped_limit += 1;
                        return;
                    }
                    let img_bytes: u64 = self.items.iter().map(|i| i.size).sum();
                    if img_bytes.saturating_add(sz) > FEEDBACK_MAX_TOTAL_MEDIA_BYTES as u64 {
                        self.skipped_total_budget += 1;
                        return;
                    }
                    self.added_clip_name = Some(raw_name.to_string());
                    self.clip = Some(FeedbackClipItem {
                        name: raw_name.to_string(),
                        size: sz,
                        data_uri: uri,
                        mime_type: mime.to_string(),
                        duration_sec: 0.0,
                    });
                    return;
                }
                if self.items.len() >= FEEDBACK_MAX_IMAGES {
                    self.skipped_limit += 1;
                    return;
                }
                if sz as usize > FEEDBACK_MAX_IMAGE_BYTES {
                    self.skipped_too_large += 1;
                    return;
                }
                if total_feedback_media_bytes(&self.items, self.clip.as_ref()).saturating_add(sz)
                    > FEEDBACK_MAX_TOTAL_MEDIA_BYTES as u64
                {
                    self.skipped_total_budget += 1;
                    return;
                }
                if let Ok((idx, final_name)) =
                    append_feedback_screenshot(&mut self.items, raw_name, sz, uri)
                {
                    self.added_images += 1;
                    self.last_added_idx = idx;
                    self.last_added_name = final_name;
                }
            }

            fn push_path(&mut self, path_str: &str) {
                match load_local_media_as_data_uri(Path::new(path_str)) {
                    Ok(FeedbackLoadedMedia::Image { uri, name, size }) => {
                        self.push_uri(&name, size, "image", uri);
                    }
                    Ok(FeedbackLoadedMedia::Clip(c)) => {
                        self.push_uri(&c.name, c.size, "clip", c.data_uri);
                    }
                    Err(err) => {
                        self.last_err = Some(err);
                    }
                }
            }
        }

        let init_items = load_feedback_screenshots(&self.ui_strings);
        let init_clip = load_feedback_clip(&self.ui_strings);
        let init_len = init_items.len();
        let mut acc = PickBatchAcc {
            items: init_items,
            clip: init_clip,
            added_images: 0,
            added_clip_name: None,
            last_added_idx: init_len,
            last_added_name: String::new(),
            skipped_limit: 0,
            skipped_too_large: res
                .get("skippedOversized")
                .or_else(|| res.get("skippedTooLarge"))
                .or_else(|| res.get("tooLargeCount"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize,
            skipped_total_budget: 0,
            last_err: (res
                .get("skippedUnsupported")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                > 0)
                .then(|| {
                    i18n::t_or_str(
                        "",
                        "仅支持 PNG / JPG / WebP 截图，以及 GIF / MP4 / WebM 短录屏",
                        "Only PNG, JPG, WebP images and GIF, MP4, WebM short clips are supported",
                    )
                }),
        };

        if let Some(arr) = res
            .get("images")
            .or_else(|| res.get("screenshots"))
            .or_else(|| res.get("files"))
            .and_then(Value::as_array)
        {
            for entry in arr {
                if let Some(p) = entry.as_str() {
                    acc.push_path(p);
                    continue;
                }
                if entry
                    .get("tooLarge")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    acc.skipped_too_large += 1;
                    continue;
                }
                if let Some(uri) = entry
                    .get("dataUri")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let fname = entry
                        .get("name")
                        .or_else(|| entry.get("fileName"))
                        .and_then(Value::as_str)
                        .unwrap_or("attachment.png");
                    let kind_hint = entry.get("kind").and_then(Value::as_str).unwrap_or("");
                    let sz = entry
                        .get("size")
                        .or_else(|| entry.get("byteSize"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    acc.push_uri(fname, sz, kind_hint, uri.to_string());
                } else if let Some(p) = entry
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    acc.push_path(p);
                }
            }
        } else if let Some(paths) = res.get("paths").and_then(Value::as_array) {
            for p in paths.iter().filter_map(Value::as_str) {
                acc.push_path(p);
            }
        } else if let Some(uri) = res
            .get("dataUri")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let fname = res
                .get("name")
                .or_else(|| res.get("fileName"))
                .and_then(Value::as_str)
                .unwrap_or("attachment.png");
            let kind_hint = res.get("kind").and_then(Value::as_str).unwrap_or("");
            let sz = res
                .get("size")
                .or_else(|| res.get("byteSize"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            acc.push_uri(fname, sz, kind_hint, uri.to_string());
        } else if let Some(p) = res
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            acc.push_path(p);
        }

        let PickBatchAcc {
            items,
            clip,
            added_images,
            added_clip_name,
            last_added_idx,
            last_added_name,
            skipped_limit,
            skipped_too_large,
            skipped_total_budget,
            last_err,
        } = acc;

        if added_images > 0 || added_clip_name.is_some() {
            save_feedback_screenshots(&mut self.ui_strings, &items);
            save_feedback_clip(&mut self.ui_strings, clip.as_ref());
            self.ui_strings.remove("fb_error");
            let toast_msg = if let Some(clip_name) = added_clip_name {
                if added_images > 0 {
                    fmt_bilingual(
                        "已添加 {{imgs}} 张截图与短录屏 ({{clip}})",
                        "Added {{imgs}} screenshot(s) and short clip ({{clip}})",
                        &[
                            ("imgs", &added_images.to_string()),
                            ("clip", &clip_name),
                        ],
                    )
                } else {
                    fmt_bilingual(
                        "已添加短录屏 ({{clip}})",
                        "Added short clip ({{clip}})",
                        &[("clip", &clip_name)],
                    )
                }
            } else if added_images == 1
                && skipped_limit == 0
                && skipped_too_large == 0
                && skipped_total_budget == 0
            {
                fmt_bilingual(
                    "已添加第 {{index}} 张截图 ({{name}})",
                    "Added screenshot #{{index}} ({{name}})",
                    &[
                        ("index", &last_added_idx.to_string()),
                        ("name", &last_added_name),
                    ],
                )
            } else if skipped_limit > 0 || skipped_too_large > 0 || skipped_total_budget > 0 {
                fmt_bilingual(
                    "已添加 {{added}} 张截图（部分文件因超 5 MB 单文件 / 8 MB 总量或数量上限已略过）",
                    "Added {{added}} screenshot(s) (some skipped due to 5 MB file / 8 MB total or count limits)",
                    &[("added", &added_images.to_string())],
                )
            } else {
                fmt_bilingual(
                    "已添加 {{added}} 张截图（当前共 {{total}} / 5 张，最新：{{name}}）",
                    "Added {{added}} screenshot(s) ({{total}} / 5 total; latest: {{name}})",
                    &[
                        ("added", &added_images.to_string()),
                        ("total", &items.len().to_string()),
                        ("name", &last_added_name),
                    ],
                )
            };
            self.toast_text = Some((toast_msg, false));
        } else if skipped_too_large > 0 {
            let msg = i18n::t_or_str(
                "",
                "所选文件超过 5 MB 上限，短录屏建议压短至 10~15 秒或转为 GIF / WebP 后再粘贴",
                "Selected file exceeds the 5 MB limit; trim videos to 10-15s or convert to GIF/WebP first",
            );
            self.ui_strings.insert("fb_error".into(), msg.clone());
            self.toast_text = Some((msg, true));
        } else if skipped_total_budget > 0 {
            let msg = i18n::t_or_str(
                "",
                "附件总体积超过 8 MB 上限，请先移除部分截图或压短录屏后再添加",
                "Total attachment size exceeds the 8 MB limit; remove a screenshot or shorten the clip first",
            );
            self.ui_strings.insert("fb_error".into(), msg.clone());
            self.toast_text = Some((msg, true));
        } else if skipped_limit > 0 {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "已达附件上限（最多 5 张截图 + 1 段短录屏），请先移除不需要的文件",
                    "Attachment limit reached (max 5 screenshots + 1 short clip); remove one first",
                ),
                true,
            ));
        } else if let Some(err) = last_err {
            self.ui_strings.insert("fb_error".into(), err.clone());
            self.toast_text = Some((err, true));
        } else if let Some(raw_err) = res
            .get("errorMessage")
            .or_else(|| res.get("error"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            let msg = friendly_backend_error(raw_err);
            self.ui_strings.insert("fb_error".into(), msg.clone());
            self.toast_text = Some((msg, true));
        }
    }

    /// 渲染统一多媒体附件托盘（截图 + 用户自录短片：清晰虚线拖放区 + 选文件 + Ctrl+V 粘贴 + 微晶预览卡片）
    pub(super) fn render_feedback_media_tray(
        &self,
        pal: GpuiPalette,
        mono_font: &SharedString,
        screenshots: &[FeedbackScreenshotItem],
        clip: Option<&FeedbackClipItem>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let screenshots_count = screenshots.len();
        let clip_count = usize::from(clip.is_some());
        let media_total_count = screenshots_count + clip_count;
        let media_total_bytes = total_feedback_media_bytes(screenshots, clip);
        let at_full_quota =
            screenshots_count >= FEEDBACK_MAX_IMAGES && clip_count >= FEEDBACK_MAX_CLIPS;
        let near_budget = media_total_bytes >= (FEEDBACK_MAX_TOTAL_MEDIA_BYTES as u64 * 85) / 100;
        let quota_badge_label = fmt_bilingual(
            "截图 {{imgs}}/5 · 短录屏 {{clips}}/1",
            "Images {{imgs}}/5 · Clip {{clips}}/1",
            &[
                ("imgs", &screenshots_count.to_string()),
                ("clips", &clip_count.to_string()),
            ],
        );
        let dash_color = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.22)
        } else {
            hsla(0.0, 0.0, 0.0, 0.18)
        };

        let tray_body_el: AnyElement = if screenshots.is_empty() && clip.is_none() {
            div()
                .relative()
                .w_full()
                .rounded(px(R_CONTROL))
                .bg(pal.surface_bg)
                .overflow_hidden()
                .child(render_dashed_border_overlay(dash_color))
                .child(
                    h_dir()
                        .w_full()
                        .px(px(12.0))
                        .py(px(14.0))
                        .items_center()
                        .justify_center()
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .gap(px(4.0))
                                .items_center()
                                .flex_shrink_0()
                                .child(lucide_svg("image", 15.0).text_color(pal.accent_text))
                                .child(lucide_svg("film", 15.0).text_color(pal.text_muted)),
                        )
                        .child(
                            v_flex()
                                .items_start_dir()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "将截图或录屏文件拖放至此，或按 Ctrl+V 直接粘贴",
                                            "Drag & drop screenshots or screen recordings here, or press Ctrl+V to paste",
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or(
                                            "",
                                            "支持 PNG / JPG / WebP 截图与 GIF / MP4 / WebM 短录屏（单文件 ≤5 MB，总计 ≤8 MB）",
                                            "Supports PNG / JPG / WebP images and GIF / MP4 / WebM clips (<=5 MB each, <=8 MB total)",
                                        )),
                                ),
                        ),
                )
                .into_any_element()
        } else {
            let mut strip = h_dir()
                .w_full()
                .flex_wrap()
                .gap(px(8.0))
                .items_stretch();

            // 1. 短录屏微晶卡片（高亮边框 + 格式标签 GIF/WEBP/MP4/WEBM + 体积 + 移除）
            if let Some(c_item) = clip {
                let fmt_badge = c_item.format_badge();
                let thumb_img = c_item
                    .is_previewable_image()
                    .then(|| decode_feedback_data_uri_image_cached(&c_item.data_uri))
                    .flatten();
                let size_label = if c_item.size > 0 {
                    format_bytes_human(c_item.size)
                } else {
                    i18n::t_or_str("", "已就绪", "Ready")
                };
                let name_tip = c_item.name.clone();
                let rm_clip_tip = i18n::t_or("", "移除此短录屏", "Remove short clip");

                let clip_card = v_flex()
                    .w(px(164.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.accent_border)
                    .overflow_hidden()
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(62.0))
                            .bg(if pal.dark {
                                rgb(0x0D111A).into()
                            } else {
                                pal.control_track
                            })
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if let Some(t_img) = thumb_img {
                                img(ImageSource::Image(t_img))
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element()
                            } else {
                                h_dir()
                                    .gap(px(5.0))
                                    .items_center()
                                    .child(lucide_svg("video", 18.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .font_family(mono_font.clone())
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(fmt_badge),
                                    )
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .absolute()
                                    .top(px(4.0))
                                    .left(px(4.0))
                                    .px(px(5.5))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(pal.accent)
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Hsla::from(rgb(0xFFFFFF)))
                                    .child(fmt_badge),
                            )
                            .child(
                                div()
                                    .id("fb-rm-clip")
                                    .absolute()
                                    .top(px(4.0))
                                    .right(px(4.0))
                                    .size(px(20.0))
                                    .rounded(px(99.0))
                                    .bg(hex_alpha(0x090C14, 0xC4))
                                    .border_1()
                                    .border_color(hsla(0.0, 0.0, 1.0, 0.22))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.danger))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(rm_clip_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(old) = load_feedback_clip(&this.ui_strings) {
                                            save_feedback_clip(&mut this.ui_strings, None);
                                            this.toast_text = Some((
                                                fmt_bilingual(
                                                    "已移除短录屏：{{name}}",
                                                    "Removed short clip: {{name}}",
                                                    &[("name", &old.name)],
                                                ),
                                                false,
                                            ));
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        lucide_svg("x", 11.0).text_color(Hsla::from(rgb(0xFFFFFF))),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .px(px(7.0))
                            .py(px(5.0))
                            .gap(px(1.0))
                            .items_start_dir()
                            .child(
                                div()
                                    .id("fb-clip-name")
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(name_tip.clone()).build(w, cx)
                                    })
                                    .child(ltr_isolate(&c_item.name)),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent_text)
                                    .child(ltr_isolate(&size_label)),
                            ),
                    );
                strip = strip.child(clip_card);
            }

            // 2. 静态截图微晶缩略图卡片 (#1..#5)
            for (abs_idx, item) in screenshots.iter().enumerate() {
                let thumb_img = decode_feedback_data_uri_image_cached(&item.data_uri);
                let rm_tip = i18n::t_or("", "移除此截图", "Remove screenshot");
                let size_label = if item.size > 0 {
                    format_bytes_human(item.size)
                } else {
                    i18n::t_or_str("", "已就绪", "Ready")
                };
                let name_for_tip = item.name.clone();
                let card = v_flex()
                    .w(px(148.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .overflow_hidden()
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(62.0))
                            .bg(pal.control_track)
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if let Some(t_img) = thumb_img {
                                img(ImageSource::Image(t_img))
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element()
                            } else {
                                lucide_svg("image", 18.0)
                                    .text_color(pal.text_muted)
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .absolute()
                                    .top(px(4.0))
                                    .left(px(4.0))
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(hex_alpha(0x090C14, 0xB8))
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(Hsla::from(rgb(0xFFFFFF)))
                                    .child(format!("#{}", abs_idx + 1)),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("fb-rm-ss-{abs_idx}")))
                                    .absolute()
                                    .top(px(4.0))
                                    .right(px(4.0))
                                    .size(px(20.0))
                                    .rounded(px(99.0))
                                    .bg(hex_alpha(0x090C14, 0xC4))
                                    .border_1()
                                    .border_color(hsla(0.0, 0.0, 1.0, 0.22))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.danger))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(rm_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next =
                                            load_feedback_screenshots(&this.ui_strings);
                                        if abs_idx < next.len() {
                                            let removed = next.remove(abs_idx);
                                            save_feedback_screenshots(&mut this.ui_strings, &next);
                                            this.toast_text = Some((
                                                fmt_bilingual(
                                                    "已移除截图：{{name}}",
                                                    "Removed screenshot: {{name}}",
                                                    &[("name", &removed.name)],
                                                ),
                                                false,
                                            ));
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        lucide_svg("x", 11.0).text_color(Hsla::from(rgb(0xFFFFFF))),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .px(px(7.0))
                            .py(px(5.0))
                            .gap(px(1.0))
                            .items_start_dir()
                            .child(
                                div()
                                    .id(SharedString::from(format!("fb-ss-name-{abs_idx}")))
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(name_for_tip.clone()).build(w, cx)
                                    })
                                    .child(ltr_isolate(&item.name)),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate(&size_label)),
                            ),
                    );
                strip = strip.child(card);
            }

            v_flex()
                .w_full()
                .gap(px(6.0))
                .child(strip)
                .child(
                    div()
                        .w_full()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(i18n::t_or(
                            "",
                            "可继续拖放或按 Ctrl+V 粘贴截图 / 短录屏（最多 5 张截图 + 1 段短录屏，总计 ≤8 MB）",
                            "Continue dragging & dropping or pressing Ctrl+V to add screenshots / replace clip (max 5 images + 1 clip, <=8 MB total)",
                        )),
                )
                .into_any_element()
        };

        v_flex()
            .id("fb-screenshot-dropzone")
            .p(px(9.5))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .gap(px(8.0))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.handle_feedback_dropped_paths(paths.paths(), cx);
            }))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button(
                                    "fb-pick-local-imgs",
                                    i18n::t_or("", "添加图片或视频", "Add Image or Video"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let cur_imgs = load_feedback_screenshots(&this.ui_strings);
                                    let cur_clip = load_feedback_clip(&this.ui_strings);
                                    let remaining = (FEEDBACK_MAX_IMAGES - cur_imgs.len())
                                        + usize::from(cur_clip.is_none());
                                    if remaining == 0 {
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "已附满 5 张截图与 1 段短录屏，请先移除不需要的文件",
                                                "Maximum of 5 screenshots and 1 short clip reached; remove one first",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    }
                                    if !is_ipc_connected() {
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "独立预览模式无法打开文件选择器，可直接拖放图片或视频至此区域",
                                                "Cannot open native file picker in standalone preview; drag & drop files here instead",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    }
                                    this.fetch_rpc_into(
                                        "__fb_pick_imgs",
                                        "feedback.pickMediaFiles",
                                        json!({
                                            "maxCount": remaining,
                                            "maxBytes": FEEDBACK_MAX_IMAGE_BYTES,
                                        }),
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                std_button(
                                    "fb-paste-clip-img",
                                    i18n::t_or(
                                        "",
                                        "剪贴板粘贴 (Ctrl+V)",
                                        "Paste Clipboard (Ctrl+V)",
                                    ),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("clipboard-list"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !is_ipc_connected() {
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "独立预览模式无法读取系统剪贴板媒体",
                                                "Cannot read system clipboard media in standalone preview mode",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    }
                                    this.fetch_rpc_into(
                                        "__fb_clip_img",
                                        "feedback.readClipboardImage",
                                        json!({}),
                                        cx,
                                    );
                                })),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(5.0))
                            .items_center()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(99.0))
                                    .flex_shrink_0()
                                    .bg(if at_full_quota || near_budget {
                                        hex_alpha(0xD97706, if pal.dark { 0x2A } else { 0x16 })
                                    } else if media_total_count > 0 {
                                        pal.accent_soft
                                    } else {
                                        pal.control_track
                                    })
                                    .border_1()
                                    .border_color(if at_full_quota || near_budget {
                                        hex_alpha(0xD97706, if pal.dark { 0x58 } else { 0x3D })
                                    } else if media_total_count > 0 {
                                        pal.accent_border
                                    } else {
                                        pal.border_hairline
                                    })
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if at_full_quota || near_budget {
                                        pal.warning
                                    } else if media_total_count > 0 {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    })
                                    .child(quota_badge_label),
                            )
                            .when(media_total_bytes > 0, |row| {
                                row.child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(99.0))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .font_family(mono_font.clone())
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(ltr_isolate(&format!(
                                            "{} / 8 MB",
                                            format_bytes_human(media_total_bytes)
                                        ))),
                                )
                            })
                            .when(media_total_count > 0, |row| {
                                row.child(
                                    flat_trash_button(
                                        "fb-clear-all-ss",
                                        i18n::t_or(
                                            "",
                                            "清空全部媒体附件",
                                            "Clear all media attachments",
                                        ),
                                        pal,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        save_feedback_screenshots(&mut this.ui_strings, &[]);
                                        save_feedback_clip(&mut this.ui_strings, None);
                                        clear_feedback_thumb_cache();
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "已清空全部媒体附件",
                                                "Cleared all media attachments",
                                            ),
                                            false,
                                        ));
                                        cx.notify();
                                    })),
                                )
                            }),
                    ),
            )
            .child(tray_body_el)
            .into_any_element()
    }

    /// 反馈弹窗表单态单点 Ctrl+V 媒体粘贴执行器（支持粘贴截图与短录屏文件，满 5 图但短录屏槽仍空时继续放行）
    pub(in crate::views::settings_view) fn trigger_feedback_clipboard_image_paste(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let cur_count = load_feedback_screenshots(&self.ui_strings).len();
        let has_clip = load_feedback_clip(&self.ui_strings).is_some();
        if cur_count >= FEEDBACK_MAX_IMAGES && has_clip {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "已附满 5 张截图与 1 段短录屏，请先移除部分附件后再粘贴",
                    "Maximum of 5 screenshots and 1 short clip reached; remove one before pasting",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "独立预览模式无法读取系统剪贴板媒体",
                    "Cannot read system clipboard media in standalone preview mode",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        self.fetch_rpc_into("__fb_clip_img", "feedback.readClipboardImage", json!({}), cx);
    }
}
