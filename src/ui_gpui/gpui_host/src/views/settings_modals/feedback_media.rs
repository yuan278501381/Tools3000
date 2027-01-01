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
        let cancelled = res
            .get("cancelled")
            .or_else(|| res.get("canceled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if cancelled {
            return;
        }
        let explicit_failed = res.get("success").and_then(Value::as_bool) == Some(false)
            || res.get("ok").and_then(Value::as_bool) == Some(false);
        let explicit_err = res
            .get("errorMessage")
            .or_else(|| res.get("error"))
            .and_then(|e| {
                e.as_str()
                    .or_else(|| e.get("message").and_then(Value::as_str))
                    .or_else(|| e.get("code").and_then(Value::as_str))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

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
                    .get("selectedPath")
                    .or_else(|| entry.get("path"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    acc.push_path(p);
                }
            }
        } else if let Some(paths) = res
            .get("selectedPaths")
            .or_else(|| res.get("paths"))
            .and_then(Value::as_array)
        {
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
            .get("selectedPath")
            .or_else(|| res.get("path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            acc.push_path(p);
        } else if explicit_failed || explicit_err.is_some() {
            acc.last_err = Some(crate::ipc_errors::friendly_backend_error(
                explicit_err.as_deref().unwrap_or("operation_failed"),
            ));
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

            // 1. 短录屏微晶卡片（高亮边框 + 格式标签 GIF/WEBP/MP4/WEBM + 体积 + 移除；动图支持点击放大预览，视频保持原样）
            if let Some(c_item) = clip {
                let fmt_badge = c_item.format_badge();
                let is_previewable_clip = c_item.is_previewable_image();
                let clip_lightbox_idx = screenshots.len();
                let thumb_img = is_previewable_clip
                    .then(|| decode_feedback_data_uri_image_cached(&c_item.data_uri))
                    .flatten();
                let size_label = if c_item.size > 0 {
                    format_bytes_human(c_item.size)
                } else {
                    i18n::t_or_str("", "已就绪", "Ready")
                };
                let name_tip = c_item.name.clone();
                let rm_clip_tip = i18n::t_or("", "移除此短录屏", "Remove short clip");
                let zoom_tip = i18n::t_or("", "点击放大预览", "Click to zoom preview");

                let clip_card = v_flex()
                    .w(px(164.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.accent_border)
                    .overflow_hidden()
                    .child(
                        div()
                            .id("fb-clip-thumb")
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
                            .when(is_previewable_clip, |el| {
                                el.cursor_pointer()
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(zoom_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        set_feedback_lightbox_index(
                                            &mut this.ui_strings,
                                            Some(clip_lightbox_idx),
                                        );
                                        cx.notify();
                                    }))
                            })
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
                            .when(is_previewable_clip, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .bottom(px(4.0))
                                        .right(px(4.0))
                                        .size(px(20.0))
                                        .rounded(px(6.0))
                                        .bg(hex_alpha(0x090C14, 0xB8))
                                        .border_1()
                                        .border_color(hsla(0.0, 0.0, 1.0, 0.20))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            lucide_svg("maximize-2", 10.5)
                                                .text_color(Hsla::from(rgb(0xFFFFFF))),
                                        ),
                                )
                            })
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
                                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(old) = load_feedback_clip(&this.ui_strings) {
                                            save_feedback_clip(&mut this.ui_strings, None);
                                            let cur_shots =
                                                load_feedback_screenshots(&this.ui_strings);
                                            let remaining =
                                                collect_feedback_lightbox_items(&cur_shots, None)
                                                    .len();
                                            let clamped = resolve_feedback_lightbox_active_index(
                                                load_feedback_lightbox_index(&this.ui_strings),
                                                remaining,
                                            );
                                            set_feedback_lightbox_index(
                                                &mut this.ui_strings,
                                                clamped,
                                            );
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

            // 2. 静态截图微晶缩略图卡片 (#1..#5，点击缩略图打开窗内高清 Lightbox 大图预览，点 × 严防冒泡误触发)
            for (abs_idx, item) in screenshots.iter().enumerate() {
                let thumb_img = decode_feedback_data_uri_image_cached(&item.data_uri);
                let rm_tip = i18n::t_or("", "移除此截图", "Remove screenshot");
                let zoom_tip = i18n::t_or("", "点击放大预览", "Click to zoom preview");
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
                    .hover(move |s| s.border_color(pal.accent_border))
                    .child(
                        div()
                            .id(SharedString::from(format!("fb-ss-thumb-{abs_idx}")))
                            .relative()
                            .w_full()
                            .h(px(62.0))
                            .bg(pal.control_track)
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(move |w, cx| Tooltip::new(zoom_tip.clone()).build(w, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                set_feedback_lightbox_index(&mut this.ui_strings, Some(abs_idx));
                                cx.notify();
                            }))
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
                                    .absolute()
                                    .bottom(px(4.0))
                                    .right(px(4.0))
                                    .size(px(20.0))
                                    .rounded(px(6.0))
                                    .bg(hex_alpha(0x090C14, 0xB8))
                                    .border_1()
                                    .border_color(hsla(0.0, 0.0, 1.0, 0.20))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        lucide_svg("maximize-2", 10.5)
                                            .text_color(Hsla::from(rgb(0xFFFFFF))),
                                    ),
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
                                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let mut next =
                                            load_feedback_screenshots(&this.ui_strings);
                                        if abs_idx < next.len() {
                                            let removed = next.remove(abs_idx);
                                            save_feedback_screenshots(&mut this.ui_strings, &next);
                                            let cur_clip = load_feedback_clip(&this.ui_strings);
                                            let remaining = collect_feedback_lightbox_items(
                                                &next,
                                                cur_clip.as_ref(),
                                            )
                                            .len();
                                            let clamped = resolve_feedback_lightbox_active_index(
                                                load_feedback_lightbox_index(&this.ui_strings),
                                                remaining,
                                            );
                                            set_feedback_lightbox_index(
                                                &mut this.ui_strings,
                                                clamped,
                                            );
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
                                        set_feedback_lightbox_index(&mut this.ui_strings, None);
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

    /// 判定反馈弹窗内图片 Lightbox 预览层是否处于激活态且需要优先消费该按键（Esc 优先关闭 Lightbox，多图支持左右键切图）
    pub(in crate::views::settings_view) fn should_intercept_feedback_lightbox_key(
        &self,
        key: &str,
    ) -> bool {
        if !matches!(self.active_modal, Some(ActiveModal::Feedback))
            || self.feedback_result.is_some()
            || self.is_feedback_history_tab()
            || self
                .ui_flags
                .get("fb_preview_open")
                .copied()
                .unwrap_or(false)
        {
            return false;
        }
        let shots = load_feedback_screenshots(&self.ui_strings);
        let clip = load_feedback_clip(&self.ui_strings);
        let items = collect_feedback_lightbox_items(&shots, clip.as_ref());
        let open = resolve_feedback_lightbox_active_index(
            load_feedback_lightbox_index(&self.ui_strings),
            items.len(),
        )
        .is_some();
        resolve_feedback_lightbox_key_action(key, open, items.len(), is_rtl())
            != FeedbackLightboxKeyAction::None
    }

    /// 消费反馈弹窗图片 Lightbox 预览层的键盘事件（Esc 仅关闭 Lightbox 不关反馈弹窗；左右键循环切图）
    pub(in crate::views::settings_view) fn handle_feedback_lightbox_key_down(
        &mut self,
        key: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let shots = load_feedback_screenshots(&self.ui_strings);
        let clip = load_feedback_clip(&self.ui_strings);
        let items = collect_feedback_lightbox_items(&shots, clip.as_ref());
        let Some(cur_idx) = resolve_feedback_lightbox_active_index(
            load_feedback_lightbox_index(&self.ui_strings),
            items.len(),
        ) else {
            set_feedback_lightbox_index(&mut self.ui_strings, None);
            return false;
        };
        match resolve_feedback_lightbox_key_action(key, true, items.len(), is_rtl()) {
            FeedbackLightboxKeyAction::Close => {
                set_feedback_lightbox_index(&mut self.ui_strings, None);
                cx.notify();
                true
            }
            FeedbackLightboxKeyAction::Prev => {
                if let Some(next_idx) = step_feedback_lightbox_index(cur_idx, items.len(), -1) {
                    set_feedback_lightbox_index(&mut self.ui_strings, Some(next_idx));
                    cx.notify();
                }
                true
            }
            FeedbackLightboxKeyAction::Next => {
                if let Some(next_idx) = step_feedback_lightbox_index(cur_idx, items.len(), 1) {
                    set_feedback_lightbox_index(&mut self.ui_strings, Some(next_idx));
                    cx.notify();
                }
                true
            }
            FeedbackLightboxKeyAction::None => false,
        }
    }

    /// 渲染反馈弹窗内半透明暗幕图片放大预览层（等比自适应无裁切、顶栏元数据、多图左右切换、点击遮罩或按 Esc 仅关预览）
    pub(super) fn render_feedback_lightbox_overlay(
        &self,
        pal: GpuiPalette,
        mono_font: &SharedString,
        screenshots: &[FeedbackScreenshotItem],
        clip: Option<&FeedbackClipItem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let items = collect_feedback_lightbox_items(screenshots, clip);
        let active_idx = resolve_feedback_lightbox_active_index(
            load_feedback_lightbox_index(&self.ui_strings),
            items.len(),
        )?;
        let total = items.len();
        let active_item = &items[active_idx];
        let decoded = decode_feedback_data_uri_image_with_dims_cached(&active_item.data_uri);
        let dims = decoded.as_ref().and_then(|(_, d)| *d);
        let arc_img = decoded.map(|(img, _)| img);

        let modal_expanded = *self.ui_flags.get("modal_expanded").unwrap_or(&false);
        let vp = window.viewport_size();
        let (modal_w, modal_h) = resolve_modal_bounds(
            ModalSizeTier::Rich,
            f32::from(vp.width),
            f32::from(vp.height),
            modal_expanded,
        );
        let side_reserve = if total > 1 { 128.0 } else { 44.0 };
        let bottom_reserve = if total > 1 { 156.0 } else { 116.0 };
        let stage_max_w = (modal_w - side_reserve).max(180.0);
        let stage_max_h = (modal_h - bottom_reserve).max(160.0);
        let (disp_w, disp_h) = match dims {
            Some((nw, nh)) => compute_feedback_lightbox_display_size(nw, nh, stage_max_w, stage_max_h),
            None => (stage_max_w, stage_max_h),
        };

        let ready_fallback = i18n::t_or_str("", "已就绪", "Ready");
        let meta_text = format_feedback_lightbox_meta(dims, active_item.size, &ready_fallback);
        let name_tip = active_item.name.clone();
        let close_tip = i18n::t_or("", "关闭 (Esc)", "Close (Esc)");
        let prev_tip = i18n::t_or("", "上一张", "Previous");
        let next_tip = i18n::t_or("", "下一张", "Next");
        let footer_hint = if total > 1 {
            i18n::t_or(
                "",
                "支持左右方向键切换图片，点击空白处或按 Esc 关闭预览",
                "Use Left/Right arrow keys to switch, click backdrop or press Esc to close",
            )
        } else {
            i18n::t_or(
                "",
                "点击空白处或按 Esc 关闭预览",
                "Click backdrop or press Esc to close preview",
            )
        };
        let rtl = is_rtl();
        let prev_icon = if rtl { "chevron-right" } else { "chevron-left" };
        let next_icon = if rtl { "chevron-left" } else { "chevron-right" };

        let nav_button = |id: &'static str,
                          icon: &'static str,
                          tip: SharedString,
                          delta: isize,
                          cx: &mut Context<Self>| {
            div()
                .id(id)
                .size(px(36.0))
                .flex_shrink_0()
                .rounded(px(99.0))
                .bg(hex_alpha(0x0F172A, 0xCC))
                .border_1()
                .border_color(hsla(0.0, 0.0, 1.0, 0.22))
                .shadow(floating_shadows(true))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| {
                    s.bg(pal.accent)
                        .border_color(hsla(0.0, 0.0, 1.0, 0.36))
                })
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.modal_backdrop_guard.on_card_mouse_down();
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let cur_shots = load_feedback_screenshots(&this.ui_strings);
                    let cur_clip = load_feedback_clip(&this.ui_strings);
                    let cur_total =
                        collect_feedback_lightbox_items(&cur_shots, cur_clip.as_ref()).len();
                    if let Some(cur) = resolve_feedback_lightbox_active_index(
                        load_feedback_lightbox_index(&this.ui_strings),
                        cur_total,
                    )
                        && let Some(next_idx) = step_feedback_lightbox_index(cur, cur_total, delta) {
                            set_feedback_lightbox_index(&mut this.ui_strings, Some(next_idx));
                            cx.notify();
                        }
                }))
                .child(lucide_svg(icon, 18.0).text_color(Hsla::from(rgb(0xFFFFFF))))
        };

        let mut filmstrip = h_dir()
            .gap(px(6.0))
            .items_center()
            .justify_center()
            .flex_wrap();
        if total > 1 {
            for (idx, it) in items.iter().enumerate() {
                let is_cur = idx == active_idx;
                let mini_img = decode_feedback_data_uri_image_cached(&it.data_uri);
                let it_name = it.name.clone();
                filmstrip = filmstrip.child(
                    div()
                        .id(SharedString::from(format!("fb-lightbox-dot-{idx}")))
                        .w(px(46.0))
                        .h(px(30.0))
                        .rounded(px(6.0))
                        .overflow_hidden()
                        .bg(hex_alpha(0x0B0F19, 0xD8))
                        .border_2()
                        .border_color(if is_cur {
                            pal.accent
                        } else {
                            hsla(0.0, 0.0, 1.0, 0.22)
                        })
                        .cursor_pointer()
                        .hover(move |s| s.border_color(pal.accent))
                        .tooltip(move |w, cx| Tooltip::new(it_name.clone()).build(w, cx))
                        .on_mouse_down(
                            gpui_kit::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.modal_backdrop_guard.on_card_mouse_down();
                            }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            set_feedback_lightbox_index(&mut this.ui_strings, Some(idx));
                            cx.notify();
                        }))
                        .child(if let Some(m_img) = mini_img {
                            img(ImageSource::Image(m_img))
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .into_any_element()
                        } else {
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    lucide_svg("image", 13.0)
                                        .text_color(hsla(0.0, 0.0, 1.0, 0.72)),
                                )
                                .into_any_element()
                        }),
                );
            }
        }

        Some(
            div()
                .id("fb-lightbox-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(hsla(0.0, 0.0, 0.0, if pal.dark { 0.84 } else { 0.78 }))
                .p(px(16.0))
                .flex()
                .flex_col()
                .justify_between()
                .gap(px(12.0))
                .on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.modal_backdrop_guard
                            .on_backdrop_mouse_down(BACKDROP_TAG_FB_LIGHTBOX);
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &gpui_kit::MouseMoveEvent, _, _| {
                    this.modal_backdrop_guard
                        .on_mouse_move(ev.pressed_button == Some(gpui_kit::MouseButton::Left));
                }))
                .on_mouse_up(
                    gpui_kit::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if this
                            .modal_backdrop_guard
                            .consume_backdrop_mouse_up(BACKDROP_TAG_FB_LIGHTBOX)
                        {
                            set_feedback_lightbox_index(&mut this.ui_strings, None);
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_up_out(
                    gpui_kit::MouseButton::Left,
                    cx.listener(|this, _, _, _| {
                        this.modal_backdrop_guard.on_mouse_up_outside();
                    }),
                )
                // ── 顶部信息胶囊栏：序号 + 格式 + 文件名 | 分辨率/大小 + 关闭 ──
                .child(
                    h_dir()
                        .id("fb-lightbox-topbar")
                        .w_full()
                        .flex_shrink_0()
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0x0F172A, 0xD8))
                        .border_1()
                        .border_color(hsla(0.0, 0.0, 1.0, 0.16))
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .on_mouse_down(
                            gpui_kit::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.modal_backdrop_guard.on_card_mouse_down();
                            }),
                        )
                        .on_mouse_up(
                            gpui_kit::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.modal_backdrop_guard.on_card_mouse_up();
                            }),
                        )
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(px(7.0))
                                .when(total > 1, |row| {
                                    row.child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(7.0))
                                            .py(px(1.5))
                                            .rounded(px(99.0))
                                            .bg(pal.accent)
                                            .font_family(mono_font.clone())
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(Hsla::from(rgb(0xFFFFFF)))
                                            .child(ltr_isolate(&format!(
                                                "{} / {}",
                                                active_idx + 1,
                                                total
                                            ))),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(5.0))
                                        .bg(hsla(0.0, 0.0, 1.0, 0.12))
                                        .border_1()
                                        .border_color(hsla(0.0, 0.0, 1.0, 0.16))
                                        .font_family(mono_font.clone())
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Hsla::from(rgb(0xE2E8F0)))
                                        .child(active_item.format_badge),
                                )
                                .child(
                                    div()
                                        .id("fb-lightbox-filename")
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_BODY,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Hsla::from(rgb(0xF8FAFC)))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(name_tip.clone()).build(w, cx)
                                        })
                                        .child(ltr_isolate(&active_item.name)),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded(px(99.0))
                                        .bg(hsla(0.0, 0.0, 1.0, 0.10))
                                        .border_1()
                                        .border_color(hsla(0.0, 0.0, 1.0, 0.14))
                                        .font_family(mono_font.clone())
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(Hsla::from(rgb(0xCBD5E1)))
                                        .child(ltr_isolate(&meta_text)),
                                )
                                .child(
                                    div()
                                        .id("fb-lightbox-close")
                                        .size(px(28.0))
                                        .rounded(px(8.0))
                                        .bg(hsla(0.0, 0.0, 1.0, 0.10))
                                        .border_1()
                                        .border_color(hsla(0.0, 0.0, 1.0, 0.16))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(move |s| {
                                            s.bg(pal.danger)
                                                .border_color(hsla(0.0, 0.0, 1.0, 0.28))
                                        })
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(close_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            set_feedback_lightbox_index(&mut this.ui_strings, None);
                                            cx.notify();
                                        }))
                                        .child(
                                            lucide_svg("x", 15.0)
                                                .text_color(Hsla::from(rgb(0xFFFFFF))),
                                        ),
                                ),
                        ),
                )
                // ── 中央原图等比自适应画布舞台（多图自动显示左右切换箭，单图自动隐藏） ──
                .child(
                    h_dir()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .items_center()
                        .justify_center()
                        .gap(px(12.0))
                        .when(total > 1, |row| {
                            row.child(nav_button("fb-lightbox-prev", prev_icon, prev_tip, -1, cx))
                        })
                        .child(
                            div()
                                .id("fb-lightbox-image-frame")
                                .w(px(disp_w))
                                .h(px(disp_h))
                                .max_w_full()
                                .max_h_full()
                                .rounded(px(R_CARD))
                                .bg(hex_alpha(0x0B0F19, 0xCC))
                                .border_1()
                                .border_color(hsla(0.0, 0.0, 1.0, 0.18))
                                .shadow(floating_shadows(true))
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_mouse_down(
                                    gpui_kit::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.modal_backdrop_guard.on_card_mouse_down();
                                    }),
                                )
                                .on_mouse_up(
                                    gpui_kit::MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.modal_backdrop_guard.on_card_mouse_up();
                                    }),
                                )
                                .child(if let Some(img_arc) = arc_img {
                                    img(ImageSource::Image(img_arc))
                                        .size_full()
                                        .object_fit(ObjectFit::Contain)
                                        .into_any_element()
                                } else {
                                    lucide_svg("image", 36.0)
                                        .text_color(hsla(0.0, 0.0, 1.0, 0.55))
                                        .into_any_element()
                                }),
                        )
                        .when(total > 1, |row| {
                            row.child(nav_button("fb-lightbox-next", next_icon, next_tip, 1, cx))
                        }),
                )
                // ── 底部导览与快捷提示 ──
                .child(
                    v_flex()
                        .id("fb-lightbox-footer")
                        .flex_shrink_0()
                        .w_full()
                        .items_center()
                        .gap(px(6.0))
                        .on_mouse_down(
                            gpui_kit::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.modal_backdrop_guard.on_card_mouse_down();
                            }),
                        )
                        .on_mouse_up(
                            gpui_kit::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.modal_backdrop_guard.on_card_mouse_up();
                            }),
                        )
                        .when(total > 1, |col| col.child(filmstrip))
                        .child(
                            div()
                                .px(px(10.0))
                                .py(px(3.0))
                                .rounded(px(99.0))
                                .bg(hex_alpha(0x0F172A, 0xC4))
                                .border_1()
                                .border_color(hsla(0.0, 0.0, 1.0, 0.12))
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Hsla::from(rgb(0xCBD5E1)))
                                .child(footer_hint),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod feedback_lightbox_tests {
    use super::*;

    fn make_minimal_png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        out.extend_from_slice(&(13u32.to_be_bytes()));
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&ihdr);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(1u32.to_be_bytes()));
        out.extend_from_slice(b"IDAT");
        out.push(0x00);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(0u32.to_be_bytes()));
        out.extend_from_slice(b"IEND");
        out.extend_from_slice(&[0, 0, 0, 0]);
        out
    }

    #[test]
    fn lightbox_collects_images_and_gif_but_excludes_videos() {
        let shots = vec![
            FeedbackScreenshotItem {
                name: "s1.png".into(),
                size: 2048,
                data_uri: "data:image/png;base64,AAAA".into(),
            },
            FeedbackScreenshotItem {
                name: "s2.jpg".into(),
                size: 4096,
                data_uri: "data:image/jpeg;base64,BBBB".into(),
            },
        ];
        let mp4_clip = FeedbackClipItem {
            name: "demo.mp4".into(),
            size: 102_400,
            data_uri: "data:video/mp4;base64,CCCC".into(),
            mime_type: "video/mp4".into(),
            duration_sec: 5.0,
        };
        let with_video = collect_feedback_lightbox_items(&shots, Some(&mp4_clip));
        assert_eq!(with_video.len(), 2);
        assert_eq!(with_video[0].format_badge, "PNG");
        assert_eq!(with_video[1].format_badge, "JPG");

        let webm_clip = FeedbackClipItem {
            name: "demo.webm".into(),
            size: 80_000,
            data_uri: "data:video/webm;base64,DDDD".into(),
            mime_type: "video/webm".into(),
            duration_sec: 4.0,
        };
        assert_eq!(
            collect_feedback_lightbox_items(&shots, Some(&webm_clip)).len(),
            2
        );

        let gif_clip = FeedbackClipItem {
            name: "repro.gif".into(),
            size: 50_000,
            data_uri: "data:image/gif;base64,EEEE".into(),
            mime_type: "image/gif".into(),
            duration_sec: 3.0,
        };
        let with_gif = collect_feedback_lightbox_items(&shots, Some(&gif_clip));
        assert_eq!(with_gif.len(), 3);
        assert_eq!(with_gif[2].name, "repro.gif");
        assert_eq!(with_gif[2].format_badge, "GIF");
    }

    #[test]
    fn lightbox_index_clamping_and_stepping_handle_single_and_multi_items() {
        assert_eq!(resolve_feedback_lightbox_active_index(Some(0), 0), None);
        assert_eq!(resolve_feedback_lightbox_active_index(None, 3), None);
        assert_eq!(resolve_feedback_lightbox_active_index(Some(4), 2), Some(1));
        assert_eq!(resolve_feedback_lightbox_active_index(Some(1), 3), Some(1));

        // 单图不切图
        assert_eq!(step_feedback_lightbox_index(0, 1, 1), None);
        assert_eq!(step_feedback_lightbox_index(0, 1, -1), None);

        // 多图循环切换
        assert_eq!(step_feedback_lightbox_index(0, 3, -1), Some(2));
        assert_eq!(step_feedback_lightbox_index(2, 3, 1), Some(0));
        assert_eq!(step_feedback_lightbox_index(1, 3, 1), Some(2));

        let mut store = HashMap::new();
        assert_eq!(load_feedback_lightbox_index(&store), None);
        set_feedback_lightbox_index(&mut store, Some(2));
        assert_eq!(load_feedback_lightbox_index(&store), Some(2));
        set_feedback_lightbox_index(&mut store, None);
        assert_eq!(load_feedback_lightbox_index(&store), None);
    }

    #[test]
    fn lightbox_key_routing_prioritizes_esc_and_respects_rtl() {
        // 未打开时不拦截任何键
        assert_eq!(
            resolve_feedback_lightbox_key_action("escape", false, 3, false),
            FeedbackLightboxKeyAction::None
        );
        assert_eq!(
            resolve_feedback_lightbox_key_action("left", false, 3, false),
            FeedbackLightboxKeyAction::None
        );

        // 打开时按 Esc 优先仅关闭 Lightbox
        assert_eq!(
            resolve_feedback_lightbox_key_action("escape", true, 1, false),
            FeedbackLightboxKeyAction::Close
        );
        assert_eq!(
            resolve_feedback_lightbox_key_action("Escape", true, 4, true),
            FeedbackLightboxKeyAction::Close
        );

        // 单图忽略左右键
        assert_eq!(
            resolve_feedback_lightbox_key_action("left", true, 1, false),
            FeedbackLightboxKeyAction::None
        );
        assert_eq!(
            resolve_feedback_lightbox_key_action("right", true, 1, false),
            FeedbackLightboxKeyAction::None
        );

        // 多图 LTR / RTL 左右键映射
        assert_eq!(
            resolve_feedback_lightbox_key_action("left", true, 3, false),
            FeedbackLightboxKeyAction::Prev
        );
        assert_eq!(
            resolve_feedback_lightbox_key_action("right", true, 3, false),
            FeedbackLightboxKeyAction::Next
        );
        assert_eq!(
            resolve_feedback_lightbox_key_action("left", true, 3, true),
            FeedbackLightboxKeyAction::Next
        );
        assert_eq!(
            resolve_feedback_lightbox_key_action("right", true, 3, true),
            FeedbackLightboxKeyAction::Prev
        );
    }

    #[test]
    fn lightbox_dimensions_aspect_fit_and_meta_formatting_are_exact() {
        let png = make_minimal_png_bytes(1920, 1080);
        assert_eq!(
            parse_image_dimensions_from_bytes("image/png", &png),
            Some((1920, 1080))
        );

        let uri = format!("data:image/png;base64,{}", encode_base64_standard(&png));
        let decoded = decode_feedback_data_uri_image_with_dims(&uri);
        assert!(decoded.is_some());
        assert_eq!(decoded.unwrap().1, Some((1920, 1080)));

        // 超宽大图等比缩放贴合视口，保持 16:9 纵横比不裁切不变形
        let (dw, dh) = compute_feedback_lightbox_display_size(1920, 1080, 800.0, 600.0);
        assert!((dw - 800.0).abs() < 0.01);
        assert!((dh - 450.0).abs() < 0.01);

        // 超高长图按高度约束等比缩小
        let (tw, th) = compute_feedback_lightbox_display_size(600, 1800, 800.0, 600.0);
        assert!((tw - 200.0).abs() < 0.01);
        assert!((th - 600.0).abs() < 0.01);

        // 小图最多放大 2x 不失真爆像素
        let (sw, sh) = compute_feedback_lightbox_display_size(120, 80, 800.0, 600.0);
        assert!((sw - 240.0).abs() < 0.01);
        assert!((sh - 160.0).abs() < 0.01);

        assert_eq!(
            format_feedback_lightbox_meta(Some((1920, 1080)), 2048, "Ready"),
            "1920 \u{00D7} 1080 \u{00B7} 2 KB"
        );
        assert_eq!(
            format_feedback_lightbox_meta(Some((640, 480)), 0, "Ready"),
            "640 \u{00D7} 480"
        );
        assert_eq!(
            format_feedback_lightbox_meta(None, 0, "Ready"),
            "Ready"
        );
    }
}
