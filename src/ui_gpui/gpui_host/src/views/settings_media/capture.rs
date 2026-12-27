// ─────────────────────────────────────────────────────────────────────────────
// settings_media/capture.rs — 截图快捷栏、文件名模板编辑器、贴图 32 组与固定选区工作台
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 截图自动保存默认文件名模板与 8 枚支持占位符（1:1 对齐 C++ CaptureFilenameTemplate.h 命名模板引擎）
pub(super) const DEFAULT_CAPTURE_FILENAME_TEMPLATE: &str = "Tools3000_{datetime}";

pub(super) const CAPTURE_FILENAME_TOKENS: &[(&str, &str, &str)] = &[
    ("{datetime}", "日期时间", "Date & Time"),
    ("{date}", "日期", "Date"),
    ("{time}", "时间", "Time"),
    ("{app}", "来源应用", "Source App"),
    ("{window}", "窗口标题", "Window Title"),
    ("{w}", "宽度", "Width"),
    ("{h}", "高度", "Height"),
    ("{seq}", "序号", "Sequence"),
];

/// 智能向文件名模板末尾追加占位符（按需自动补 `_` 分隔，避免黏连或多余下划线）
pub(super) fn append_capture_filename_token(current: &str, token: &str) -> String {
    let trimmed = current.trim_end();
    if trimmed.is_empty() {
        return token.to_string();
    }
    if trimmed.ends_with(['_', '-', ' ', '.', '/']) {
        format!("{trimmed}{token}")
    } else {
        format!("{trimmed}_{token}")
    }
}

/// 清洗 Windows 非法文件名字符并防范保留设备名与超长主干
pub(super) fn sanitize_capture_filename_stem(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let forbidden = matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            || (ch as u32) < 0x20
            || ch == '\x7F';
        cleaned.push(if forbidden { '_' } else { ch });
    }
    let mut stem: String = cleaned
        .trim()
        .trim_end_matches(['.', ' '])
        .chars()
        .take(120)
        .collect();
    while stem.ends_with(['.', ' ']) {
        stem.pop();
    }
    if stem.is_empty() || stem.chars().all(|c| c == '_' || c == '.') {
        return "Tools3000_20261216_193045".to_string();
    }
    let upper_base = stem
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    let is_reserved = matches!(
        upper_base.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_reserved {
        stem.push_str("_capture");
    }
    stem
}

/// 实时渲染截图自动保存文件名模板预览（模拟 20261216_193045 / Code / main.cpp / 1920x1080 / 001 并按 Windows 规则清洗非法字符）
pub(super) fn preview_capture_filename_template(tmpl: &str, ext: &str) -> String {
    let source = if tmpl.trim().is_empty() {
        DEFAULT_CAPTURE_FILENAME_TEMPLATE
    } else {
        tmpl.trim()
    };

    let mut expanded = String::with_capacity(source.len() + 32);
    let bytes = source.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(rel_end) = source[i + 1..].find('}')
                && rel_end > 0 && rel_end <= 16 {
                    let key = &source[i + 1..i + 1 + rel_end];
                    let replacement = match key.to_ascii_lowercase().as_str() {
                        "datetime" => Some("20261216_193045"),
                        "date" => Some("20261216"),
                        "time" => Some("193045"),
                        "app" => Some("Code"),
                        "window" | "title" => Some("main.cpp"),
                        "w" | "width" => Some("1920"),
                        "h" | "height" => Some("1080"),
                        "seq" => Some("001"),
                        _ => None,
                    };
                    if let Some(val) = replacement {
                        expanded.push_str(val);
                        i = i + 1 + rel_end + 1;
                        continue;
                    }
                }
        let ch = source[i..].chars().next().unwrap_or('_');
        expanded.push(ch);
        i += ch.len_utf8();
    }

    let norm_ext: String = ext
        .trim()
        .trim_start_matches('.')
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let final_ext = if norm_ext.is_empty() {
        "png".to_string()
    } else {
        norm_ext
    };

    let stem = sanitize_capture_filename_stem(&expanded);
    let dot_ext = format!(".{final_ext}");
    if stem.to_ascii_lowercase().ends_with(&dot_ext) {
        stem
    } else {
        format!("{stem}{dot_ext}")
    }
}

/// 解析「另存为默认文件名模板」实时预览结果及是否处于继承自动保存规则态
///
/// 语义 1:1 对齐 C++ `CaptureFilenameTemplate.h::formatSaveAsCaptureFilename`：
/// - `saveas_tmpl` 去空白后为空时，返回 `(preview, true)`，沿用 `auto_save_tmpl`（若亦为空则回退 `DEFAULT_CAPTURE_FILENAME_TEMPLATE`）；
/// - `saveas_tmpl` 非空时，返回 `(preview, false)`，独立按 `saveas_tmpl` 渲染预览。
pub(super) fn resolve_capture_saveas_filename_preview(
    saveas_tmpl: &str,
    auto_save_tmpl: &str,
    ext: &str,
) -> (String, bool) {
    let trimmed_saveas = saveas_tmpl.trim();
    if trimmed_saveas.is_empty() {
        let effective = if auto_save_tmpl.trim().is_empty() {
            DEFAULT_CAPTURE_FILENAME_TEMPLATE
        } else {
            auto_save_tmpl.trim()
        };
        (preview_capture_filename_template(effective, ext), true)
    } else {
        (preview_capture_filename_template(trimmed_saveas, ext), false)
    }
}

/// 实时渲染「另存为默认文件名模板」预览文件名（空串自动继承 `auto_save_tmpl` 或默认模板）
#[cfg(test)]
pub(super) fn preview_capture_saveas_filename_template(
    saveas_tmpl: &str,
    auto_save_tmpl: &str,
    ext: &str,
) -> String {
    resolve_capture_saveas_filename_preview(saveas_tmpl, auto_save_tmpl, ext).0
}


/// 固定选区 4 档快速居中尺寸预设
pub(super) const REGION_QUICK_PRESETS: &[(&str, i64, i64)] = &[
    ("1280×720", 1280, 720),
    ("1920×1080", 1920, 1080),
    ("1080×1080", 1080, 1080),
    ("800×600", 800, 600),
];

/// 贴图分组 12 色官方调色盘预设（对齐 ui/src/tray/trayRegistry.ts）
pub(super) const PIN_GROUP_PRESET_COLORS: &[(&str, &str, u32)] = &[
    ("#0EA5E9", "天青蓝", 0x0EA5E9),
    ("#10B981", "翡翠绿", 0x10B981),
    ("#F59E0B", "琥珀黄", 0xF59E0B),
    ("#EC4899", "玫瑰粉", 0xEC4899),
    ("#8B5CF6", "极光紫", 0x8B5CF6),
    ("#06B6D4", "冰川青", 0x06B6D4),
    ("#F97316", "珊瑚橙", 0xF97316),
    ("#84CC16", "青柠绿", 0x84CC16),
    ("#6366F1", "靛青蓝", 0x6366F1),
    ("#EF4444", "绯红", 0xEF4444),
    ("#14B8A6", "青瓷绿", 0x14B8A6),
    ("#D946EF", "品红紫", 0xD946EF),
];

impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 截图与录屏工作台 (capture) — 4 子页签全真补齐
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_capture_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "screenshot" => v_flex()
                .w_full()
                .min_w_0()
                .gap(px(12.0))
                .child(self.render_feature_toggle_strip(
                    "screenshot",
                    i18n::t_or("", "区域截图独立开关", "Screenshot Feature Toggle"),
                    i18n::t_or("", "关闭后将禁用区域截图热键与入口，不影响贴图或录屏模块", "Disables screenshot capture hotkeys and entry points without affecting pin or recording."),
                    "camera",
                    pal,
                    cx,
                ))
                .child(self.render_capture_screenshot_quickbar(pal, window, cx))
                .into_any_element(),
            "pin_region" => v_flex()
                .w_full()
                .min_w_0()
                .gap(px(12.0))
                .child(self.render_feature_toggle_strip(
                    "pin",
                    i18n::t_or("", "屏幕贴图独立开关", "Screen Pin Feature Toggle"),
                    i18n::t_or("", "关闭后将禁用桌面贴图与置顶参考图能力，不影响截图或录屏", "Disables on-screen pinning without affecting screenshot or recording."),
                    "pin",
                    pal,
                    cx,
                ))
                .child(self.render_capture_pin_region_workbench(pal, is_narrow, window, cx))
                .into_any_element(),
            "recording" => v_flex()
                .w_full()
                .min_w_0()
                .gap(px(12.0))
                .child(self.render_feature_toggle_strip(
                    "recording",
                    i18n::t_or("", "屏幕录像独立开关", "Screen Recording Feature Toggle"),
                    i18n::t_or("", "关闭后将禁用屏幕录制与演播室运镜能力，不影响截图或贴图", "Disables screen recording and studio zoom without affecting screenshot or pin."),
                    "video",
                    pal,
                    cx,
                ))
                .child(self.render_recording_encoder_status_card(pal, cx))
                .child(self.render_capture_recording_workbench(pal, is_narrow, window, cx))
                .into_any_element(),
            "studio" => self
                .render_capture_studio_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            _ => div().into_any_element(),
        }
    }


    /// Tab 3 (`recording`): 真实可用录屏硬件/软件视频编码器探测状态胶囊卡（严禁伪报硬编）
    fn render_recording_encoder_status_card(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let rec_mode = self.domains.get("recording").and_then(|v| v.get("encoderMode")).and_then(Value::as_str).unwrap_or("auto");
        let cap_obj = self.rec_capabilities.get("encoderCapabilities");
        let enc_arr = self.rec_capabilities.get("encoders").and_then(Value::as_array);
        let probed = cap_obj.is_some() || enc_arr.map(|a| !a.is_empty()).unwrap_or(false);
        let has_enc_hw = |id: &str| enc_arr.map(|a| a.iter().any(|e| e.get("name").and_then(Value::as_str) == Some(id) && e.get("hardware").and_then(Value::as_bool).unwrap_or(false))).unwrap_or(false);
        let native_h264 = cap_obj.and_then(|o| o.get("nativeD3d11H264")).and_then(Value::as_bool).unwrap_or_else(|| has_enc_hw("h264_d3d11_mf"));
        let native_hevc = cap_obj.and_then(|o| o.get("nativeD3d11Hevc")).and_then(Value::as_bool).unwrap_or_else(|| has_enc_hw("hevc_d3d11_mf"));
        let gpu_name = cap_obj.and_then(|o| o.get("adapterName")).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let mut discrete_tags: Vec<&'static str> = Vec::new();
        if let Some(arr) = cap_obj.and_then(|o| o.get("ffmpegHardwareCodecs")).and_then(Value::as_array) {
            for s in arr.iter().filter_map(Value::as_str) {
                let tag = if s.contains("_nvenc") { Some("NVENC") } else if s.contains("_amf") { Some("AMF") } else if s.contains("_qsv") { Some("QSV") } else { None };
                if let Some(t) = tag && !discrete_tags.contains(&t) { discrete_tags.push(t); }
            }
        }
        let sw_primary = cap_obj.and_then(|o| o.get("softwareCodecs")).and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str).unwrap_or("libx264").to_string();
        let blocked_cnt = cap_obj.and_then(|o| o.get("blockedCodecs")).and_then(Value::as_array).map(Vec::len).unwrap_or(0);
        let hw_ready = cap_obj.and_then(|o| o.get("hardwareAvailable")).and_then(Value::as_bool)
            .unwrap_or_else(|| native_h264 || native_hevc || !discrete_tags.is_empty() || enc_arr.map(|a| a.iter().any(|e| e.get("hardware").and_then(Value::as_bool).unwrap_or(false))).unwrap_or(false));

        let mut parts: Vec<String> = Vec::new();
        if native_h264 || native_hevc {
            parts.push(if gpu_name.is_empty() { "D3D11 MF".into() } else { format!("D3D11 MF · {gpu_name}") });
        }
        for t in &discrete_tags { parts.push((*t).into()); }
        if parts.is_empty() && hw_ready {
            let lbl = cap_obj.and_then(|o| o.get("preferredLabel")).and_then(Value::as_str).unwrap_or("GPU");
            parts.push(if gpu_name.is_empty() { lbl.into() } else { format!("{lbl} · {gpu_name}") });
        }
        let hw_summary = parts.join(" / ");
        let (dot_color, pill_text, desc_text) = if !probed {
            (pal.text_muted, i18n::tr_zh_str("正在检测本机视频编码器"), i18n::tr_zh_str("自动识别原生 D3D11 硬件 MFT、独立显卡硬编与 CPU 软编能力"))
        } else if hw_ready {
            (pal.success, i18n::tr_zh_fmt_str("已就绪：硬件编码 ({{backend}})", &[("backend", hw_summary.as_str())]), i18n::tr_zh_str("已核实真实 GPU 硬件编码通道，录屏将优先零拷贝硬编并在异常时自动兜底软编"))
        } else if rec_mode == "hardware" {
            (pal.warning, i18n::tr_zh_fmt_str("仅软件编码 ({{sw}})", &[("sw", sw_primary.as_str())]), i18n::tr_zh_str("未检测到可用 GPU 硬件编码器，当前「仅硬件」策略可能导致无法开录，建议切回「自动」"))
        } else {
            (pal.text_muted, i18n::tr_zh_fmt_str("仅软件编码 ({{sw}})", &[("sw", sw_primary.as_str())]), i18n::tr_zh_str("当前未检测到可用的 GPU 硬件编码器，录屏将诚实使用 CPU 软编且绝不伪报硬编"))
        };

        elevated_card(pal).p(px(14.0)).gap(px(8.0))
            .child(
                h_dir().w_full().min_w_0().items_center().justify_between().flex_wrap().gap(px(8.0))
                    .child(
                        h_dir().flex_1().min_w_0().items_center().flex_wrap().gap(px(8.0))
                            .child(lucide_svg("cpu", 15.0).text_color(pal.accent_text))
                            .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_primary).child(i18n::tr_zh_str("录屏硬件编码状态")))
                            .child(status_pill(dot_color, pill_text, pal))
                            .when(blocked_cnt > 0, |r| {
                                let cnt_s = blocked_cnt.to_string();
                                r.child(status_pill(pal.warning, i18n::tr_zh_fmt_str("已熔断 {{count}} 个异常硬编", &[("count", cnt_s.as_str())]), pal))
                            }),
                    )
                    .child(
                        std_button("rec-hw-cap-reprobe", i18n::tr_zh_str("重新检测"), BTN_H_COMPACT)
                            .outline().flex_shrink_0().icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action_and_refresh("recording.resetEncoderCache", json!({}), i18n::tr_zh_str("已清除编码器缓存，下次录屏将重新检测"), "capture", cx);
                                this.fetch_rpc_into("_rec_caps", "recording.getCapabilities", json!({}), cx);
                            })),
                    ),
            )
            .child(
                h_dir().w_full().min_w_0().items_center().justify_between().flex_wrap().gap(px(8.0))
                    .child(div().flex_1().min_w_0().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM)
                        .text_color(if !hw_ready && probed && rec_mode == "hardware" { pal.warning } else { pal.text_muted }).child(desc_text))
                    .when(probed, |r| {
                        r.child(
                            h_dir().flex_shrink_0().gap(px(5.0)).flex_wrap()
                                .when(native_h264, |c| c.child(micro_tag("D3D11 H.264", true, pal)))
                                .when(native_hevc, |c| c.child(micro_tag("D3D11 HEVC", true, pal)))
                                .children(discrete_tags.into_iter().map(|t| micro_tag(t, true, pal)))
                                .child(micro_tag(sw_primary, false, pal)),
                        )
                    }),
            )
    }

    /// Tab 1 (`screenshot`): 截图实时状态、延时截图快捷直达与一键恢复默认动作键条
    fn render_capture_screenshot_quickbar(
        &mut self,
        pal: GpuiPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cap_dom = self.domains.get("capture");
        let hk_dom = self.domains.get("hotkeys");
        let shot_hk = hk_dom
            .and_then(|h| h.get("Screenshot"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let save_to_file = cap_dom
            .and_then(|v| v.get("saveToFile"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let copy_to_clip = cap_dom
            .and_then(|v| v.get("copyToClipboard"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let fmt = cap_dom
            .and_then(|v| v.get("format"))
            .and_then(Value::as_str)
            .unwrap_or("png")
            .to_ascii_uppercase();
        let delay_secs = cap_dom
            .and_then(|v| v.get("captureDelaySeconds"))
            .and_then(Value::as_i64)
            .unwrap_or(3)
            .clamp(1, 10);

        let mut custom_count = 0usize;
        for &(field, _, _, dft) in DEFAULT_CAPTURE_ACTION_SHORTCUTS {
            let cur = cap_dom
                .and_then(|v| v.get(field))
                .and_then(Value::as_str)
                .unwrap_or(dft);
            if !cur.trim().eq_ignore_ascii_case(dft) {
                custom_count += 1;
            }
        }
        let any_custom = custom_count > 0;
        let show_custom_delay_btn = delay_secs != 3 && delay_secs != 5;

        elevated_card(pal)
            .p(px(14.0))
            .gap(px(10.0))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(lucide_svg("camera", 15.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("区域截图快览")),
                            )
                            .child(kbd_combo(&shot_hk, pal))
                            .child(micro_tag(
                                if copy_to_clip { i18n::tr_zh_str("自动复制") } else { i18n::tr_zh_str("不自动复制") },
                                copy_to_clip,
                                pal,
                            ))
                            .child(micro_tag(
                                if save_to_file {
                                    i18n::tr_zh_fmt_str("自动落盘 {{fmt}}", &[("fmt", &fmt.to_string())])
                                } else {
                                    i18n::tr_zh_str("仅内存暂存")
                                },
                                save_to_file,
                                pal,
                            ))
                            .when(any_custom, |r| {
                                r.child(status_pill(
                                    pal.accent,
                                    i18n::tr_zh_fmt_str("已自定义 {{custom_count}} 项选区内动作键", &[("custom_count", &format!("{}", custom_count))]),
                                    pal,
                                ))
                            }),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .when(any_custom, |r| {
                                r.child(
                                    std_button(
                                        "cap-reset-5-sc",
                                        i18n::tr_zh_str("恢复 5 项默认动作键"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let payload = json!({
                                            "shortcutPin": "Ctrl+T",
                                            "shortcutOcr": "Ctrl+O",
                                            "shortcutTranslate": "Ctrl+Shift+T",
                                            "shortcutQrCode": "Ctrl+Q",
                                            "shortcutScrollCapture": "Ctrl+L",
                                        });
                                        let dom = this
                                            .domains
                                            .entry("capture".to_string())
                                            .or_insert_with(|| json!({}));
                                        for &(field, setting_id, _, dft) in
                                            DEFAULT_CAPTURE_ACTION_SHORTCUTS
                                        {
                                            write_dotted_value(dom, field, json!(dft));
                                            this.text_input_last_backend
                                                .insert(setting_id.to_string(), dft.to_string());
                                            if let Some(inp) =
                                                this.text_inputs.get(setting_id).cloned()
                                            {
                                                let val = dft.to_string();
                                                inp.update(cx, |s, cx| {
                                                    s.set_value(val, window, cx)
                                                });
                                            }
                                        }
                                        this.invoke_host_action_and_refresh(
                                            "capture.updateSettings",
                                            payload,
                                            i18n::tr_zh_str("已将截图界面内 5 项动作快捷键恢复为出厂默认值"),
                                            "capture",
                                            cx,
                                        );
                                    })),
                                )
                            })
                            .when(!any_custom, |r| {
                                r.child(status_pill(pal.success, i18n::tr_zh_str("选区内 5 项动作键为默认方案"), pal))
                            })
                            .child(
                                std_button(
                                    "cap-goto-ai-inpaint",
                                    i18n::tr_zh_str("AI 擦除模型"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("sparkles"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_hotkey_recording(cx);
                                    this.active_page = "ocr".to_string();
                                    this.active_sub_tab = "models".to_string();
                                    this.fetch_domain_for_page("ocr", cx);
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .child(flat_divider(pal))
            // 延时截图快捷直达条：一键启动 3s / 5s（及自定义默认秒数）倒计时截图
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.0))
                            .items_center()
                            .child(lucide_svg("alarm-clock", 14.5).text_color(pal.accent_text))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "延时截图直达（截取右键菜单与悬浮窗）",
                                                "Delayed Capture (Context Menus & Popups)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "倒计时结束瞬间冻结屏幕，留出时间展开菜单或将光标移至目标位置",
                                                "Freezes the screen after a short countdown so you can open menus or hover targets",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button(
                                    "cap-delayed-trigger-3s",
                                    i18n::t_or("", "立即 3s 延时截图", "3s Delayed Capture"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("alarm-clock"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "capture.triggerDelayed",
                                        json!({ "delaySeconds": 3 }),
                                        i18n::t_or_str(
                                            "",
                                            "已启动 3 秒延时截图倒计时",
                                            "Started 3s delayed capture countdown",
                                        ),
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                std_button(
                                    "cap-delayed-trigger-5s",
                                    i18n::t_or("", "立即 5s 延时截图", "5s Delayed Capture"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("clock"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "capture.triggerDelayed",
                                        json!({ "delaySeconds": 5 }),
                                        i18n::t_or_str(
                                            "",
                                            "已启动 5 秒延时截图倒计时",
                                            "Started 5s delayed capture countdown",
                                        ),
                                        cx,
                                    );
                                })),
                            )
                            .when(show_custom_delay_btn, |row| {
                                let sec_str = delay_secs.to_string();
                                let btn_lbl = fmt_bilingual(
                                    "按默认 {{sec}}s 延时截图",
                                    "{{sec}}s Default Delay",
                                    &[("sec", sec_str.as_str())],
                                );
                                let toast_lbl = fmt_bilingual(
                                    "已启动 {{sec}} 秒延时截图倒计时",
                                    "Started {{sec}}s delayed capture countdown",
                                    &[("sec", sec_str.as_str())],
                                );
                                row.child(
                                    std_button(
                                        "cap-delayed-trigger-custom",
                                        btn_lbl,
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("alarm-clock"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action(
                                            "capture.triggerDelayed",
                                            json!({ "delaySeconds": delay_secs }),
                                            toast_lbl.clone(),
                                            cx,
                                        );
                                    })),
                                )
                            }),
                    ),
            )
    }

    /// 判断设置项是否接入同源截图文件名模板高定编辑器
    pub(in crate::views::settings_view) fn is_capture_filename_template_setting(id: &str) -> bool {
        matches!(id, "cap-filename-tmpl" | "cap-saveas-tmpl")
    }

    /// 递增并返回指定截图文件名模板项的独立防抖序列号（互不干扰，避免快速切换编辑相互吞掉保存）
    pub(in crate::views::settings_view) fn bump_capture_template_debounce_seq(
        &mut self,
        id: &str,
    ) -> u64 {
        if id == "cap-saveas-tmpl" {
            self.cap_saveas_tmpl_debounce_seq = self.cap_saveas_tmpl_debounce_seq.wrapping_add(1);
            self.cap_saveas_tmpl_debounce_seq
        } else {
            self.cap_tmpl_debounce_seq = self.cap_tmpl_debounce_seq.wrapping_add(1);
            self.cap_tmpl_debounce_seq
        }
    }

    /// 读取指定截图文件名模板项的当前独立防抖序列号
    pub(in crate::views::settings_view) fn capture_template_debounce_seq(&self, id: &str) -> u64 {
        if id == "cap-saveas-tmpl" {
            self.cap_saveas_tmpl_debounce_seq
        } else {
            self.cap_tmpl_debounce_seq
        }
    }

    /// 截图自动保存 / 另存为文件名模板同源高定编辑器（输入框实时防抖自动保存 + 8 枚微晶占位符芯片 + 继承态实时联动预览 + 一键重置/跟随）
    pub(in crate::views::settings_view) fn render_capture_filename_template_editor(
        &mut self,
        def: &'static SettingDef,
        cur_str: &str,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_saveas = def.id == "cap-saveas-tmpl";
        let inp_entity = self.ensure_setting_input(def, cur_str, window, cx);
        let live_tmpl = inp_entity.read(cx).value().to_string();
        let cur_fmt = self
            .domains
            .get("capture")
            .and_then(|c| c.get("format"))
            .and_then(Value::as_str)
            .unwrap_or("png")
            .to_string();

        // 另存为模板留空时 0ms 实时联动读取自动保存模板（含用户在上一行尚未防抖落盘的实时草稿）
        let (preview_file, is_inheriting) = if is_saveas {
            let domain_auto_tmpl = self
                .domains
                .get("capture")
                .and_then(|c| c.get("filenameTemplate"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let live_auto_tmpl = self
                .text_inputs
                .get("cap-filename-tmpl")
                .map(|inp| {
                    let ui_val = inp.read(cx).value().to_string();
                    let last_synced = self
                        .text_input_last_backend
                        .get("cap-filename-tmpl")
                        .map(String::as_str)
                        .unwrap_or("");
                    if ui_val != last_synced {
                        ui_val
                    } else {
                        domain_auto_tmpl.to_string()
                    }
                })
                .unwrap_or_else(|| domain_auto_tmpl.to_string());
            resolve_capture_saveas_filename_preview(&live_tmpl, &live_auto_tmpl, &cur_fmt)
        } else {
            (preview_capture_filename_template(&live_tmpl, &cur_fmt), false)
        };

        let is_reset_disabled = if is_saveas {
            is_inheriting
        } else {
            live_tmpl.trim() == DEFAULT_CAPTURE_FILENAME_TEMPLATE
        };
        let reset_label = if is_saveas {
            i18n::t_or(
                "capture.saveAsFollowAutoSave",
                "跟随自动保存",
                "Follow Auto-Save",
            )
        } else {
            i18n::t_or("", "重置默认", "Reset Default")
        };
        let reset_tip = if is_saveas {
            i18n::t_or(
                "capture.saveAsFollowAutoSaveTip",
                "清空独立模板，重新沿用自动保存文件名规则",
                "Clear custom template and inherit the auto-save filename rule",
            )
        } else {
            i18n::t_or(
                "capture.filenameTemplateResetTip",
                "恢复默认模板 Tools3000_{datetime}",
                "Restore default template Tools3000_{datetime}",
            )
        };
        let reset_icon_name = if is_saveas { "link-2" } else { "rotate-ccw" };
        let mono_font = cached_mono_font_family();
        let inp_for_reset = inp_entity.clone();

        // 「另存为文件名模板」留空沿用自动保存规则时默认收拢为一行摘要，点击「单独自定义」再展开第二套 8 标签模板编辑器
        let saveas_custom_open = self
            .ui_flags
            .get("cap_saveas_custom_open")
            .copied()
            .unwrap_or(false);
        if is_saveas && is_inheriting && !saveas_custom_open {
            let preview_tip = SharedString::from(preview_file.clone());
            return v_flex()
                .w_full()
                .min_w_0()
                .child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(6.5))
                                .items_center()
                                .child(lucide_svg("link-2", 13.0).flex_shrink_0().text_color(pal.accent_text))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "另存为命名：跟随自动保存模板",
                                            "Save-As Naming: Follow Auto-Save Template",
                                        )),
                                )
                                .child(
                                    div()
                                        .id("cap-saveas-collapsed-preview")
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .truncate()
                                        .font_family(mono_font)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .text_color(pal.text_muted)
                                        .tooltip(move |w, cx| Tooltip::new(preview_tip.clone()).build(w, cx))
                                        .child(ltr_isolate(&preview_file)),
                                ),
                        )
                        .child(
                            std_button(
                                "cap-saveas-expand-btn",
                                i18n::t_or("", "单独自定义", "Customize"),
                                BTN_H_COMPACT,
                            )
                            .outline()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("pencil"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_flags.insert("cap_saveas_custom_open".into(), true);
                                cx.notify();
                            })),
                        ),
                );
        }

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(8.0))
            // 1. 模板输入框 + 一键重置默认 / 跟随自动保存
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                crate::ui_primitives::t3k_input(&inp_entity, BTN_H_STANDARD)
                                    .cleanable(true),
                            ),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("cap-tmpl-reset-{}", def.id)),
                            reset_label,
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .flex_shrink_0()
                        .disabled(is_reset_disabled)
                        .icon(t3k_btn_icon(reset_icon_name))
                        .tooltip(reset_tip)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let target = if is_saveas {
                                String::new()
                            } else {
                                DEFAULT_CAPTURE_FILENAME_TEMPLATE.to_string()
                            };
                            this.bump_capture_template_debounce_seq(def.id);
                            this.text_input_last_backend
                                .insert(def.id.to_string(), target.clone());
                            inp_for_reset
                                .update(cx, |st, cx| st.set_value(target.clone(), window, cx));
                            if is_saveas {
                                this.ui_flags.insert("cap_saveas_custom_open".into(), false);
                            }
                            this.commit_setting(def, json!(target), cx);
                        })),
                    ),
            )
            // 2. 8 枚可点击微晶占位符芯片（点击即追加并立即保存，ID 按 def.id 严格隔离防碰撞）
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(5.5))
                    .flex_wrap()
                    .items_center()
                    .children(CAPTURE_FILENAME_TOKENS.iter().enumerate().map(
                        |(ti, &(tok, zh_lbl, en_lbl))| {
                            let inp_chip = inp_entity.clone();
                            let mono = mono_font.clone();
                            let chip_desc = i18n::t_or("", zh_lbl, en_lbl);
                            let chip_tip = fmt_bilingual(
                                "点击追加 {{token}}（{{desc}}）并立即保存",
                                "Click to append {{token}} ({{desc}}) and save immediately",
                                &[("token", tok), ("desc", chip_desc.as_ref())],
                            );
                            h_dir()
                                .id(SharedString::from(format!("cap-tmpl-tok-{}-{ti}", def.id)))
                                .h(crate::typography::spx(BTN_H_COMPACT))
                                .px(crate::typography::spx(8.0))
                                .rounded(px(R_CHIP))
                                .gap(px(5.0))
                                .items_center()
                                .flex_shrink_0()
                                .cursor_pointer()
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .hover(move |s| s.bg(pal.wash).border_color(pal.accent))
                                .tooltip(move |w, cx| Tooltip::new(chip_tip.clone()).build(w, cx))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let cur = inp_chip.read(cx).value().to_string();
                                    let next = append_capture_filename_token(&cur, tok);
                                    this.bump_capture_template_debounce_seq(def.id);
                                    this.text_input_last_backend
                                        .insert(def.id.to_string(), next.clone());
                                    inp_chip.update(cx, |st, cx| {
                                        st.set_value(next.clone(), window, cx)
                                    });
                                    this.commit_setting(def, json!(next), cx);
                                }))
                                .child(
                                    div()
                                        .font_family(mono)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(ltr_isolate(tok)),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(chip_desc),
                                )
                        },
                    )),
            )
            // 3. 实时等宽预览微晶条（另存为模式清晰区分「沿用自动保存规则」与「独立规则」状态）
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .px(px(10.0))
                    .py(px(6.5))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                lucide_svg(
                                    if is_inheriting { "link-2" } else { "file-text" },
                                    13.0,
                                )
                                .text_color(if is_inheriting {
                                    pal.accent_text
                                } else {
                                    pal.text_muted
                                }),
                            )
                            .when(is_saveas, |row| {
                                row.child(micro_tag(
                                    if is_inheriting {
                                        i18n::t_or_str(
                                            "capture.saveAsInheritsBadge",
                                            "沿用自动保存规则",
                                            "Inherits Auto-Save Rule",
                                        )
                                    } else {
                                        i18n::t_or_str(
                                            "capture.saveAsCustomBadge",
                                            "独立规则",
                                            "Custom Rule",
                                        )
                                    },
                                    is_inheriting,
                                    pal,
                                ))
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("", "预览：", "Preview:")),
                            )
                            .child({
                                let preview_tip = SharedString::from(preview_file.clone());
                                div()
                                    .id(SharedString::from(format!(
                                        "cap-tmpl-live-preview-{}",
                                        def.id
                                    )))
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .truncate()
                                    .font_family(mono_font)
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .tabular_nums()
                                    .text_color(pal.text_primary)
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(preview_tip.clone()).build(w, cx)
                                    })
                                    .child(ltr_isolate(&preview_file))
                            }),
                    )
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(1.5))
                            .flex_shrink_0()
                            .rounded(px(999.0))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .text_color(pal.accent_text)
                            .child(ltr_isolate(&cur_fmt.to_ascii_uppercase())),
                    ),
            )
    }

    /// Tab 2 (`pin_region`): 固定选区 CRUD 工作台 + 贴图 32 组自定义调色盘工作台
    fn render_capture_pin_region_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // ── 1. 固定选区状态与动态输入实体 ─────────────────────────────────────
        let reg_editor_open = self
            .ui_flags
            .get("cap_reg_editor_open")
            .copied()
            .unwrap_or(false);
        let reg_edit_id = self
            .ui_strings
            .get("cap_reg_edit_id")
            .cloned()
            .unwrap_or_default();
        let reg_edit_pinned = self
            .ui_flags
            .get("cap_reg_edit_pinned")
            .copied()
            .unwrap_or(true);

        let reg_name_inp =
            self.get_or_create_input("cap-reg-name", &i18n::tr_zh_str("选区名称（选填，如 16:9 录屏框）"), window, cx);
        let reg_x_inp = self.get_or_create_input("cap-reg-x", "X", window, cx);
        let reg_y_inp = self.get_or_create_input("cap-reg-y", "Y", window, cx);
        let reg_w_inp = self.get_or_create_input("cap-reg-w", &i18n::tr_zh_str("宽 >=4"), window, cx);
        let reg_h_inp = self.get_or_create_input("cap-reg-h", &i18n::tr_zh_str("高 >=4"), window, cx);

        let total_regions = self.saved_regions.len();
        let pinned_regions = self
            .saved_regions
            .iter()
            .filter(|r| r.get("pinned").and_then(Value::as_bool).unwrap_or(false))
            .count();
        let unpinned_regions = total_regions.saturating_sub(pinned_regions);
        let regions_snapshot = self.saved_regions.clone();

        // ── 2. 贴图 32 组状态构造（零截断，无后端数据时构建 1..=6 默认目录） ──
        let total_pins = self
            .pin_group_state
            .get("totalCount")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let ungrouped = self
            .pin_group_state
            .get("ungroupedCount")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let all_hidden = self
            .pin_group_state
            .get("allHidden")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let max_group_id = self
            .pin_group_state
            .get("maxGroupId")
            .and_then(Value::as_i64)
            .unwrap_or(32)
            .clamp(1, 32);

        let catalog_entries: Vec<Value> = {
            if let Some(arr) = self
                .pin_group_state
                .get("catalog")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty())
            {
                let mut list = arr.clone();
                list.sort_by_key(|g| g.get("id").and_then(Value::as_i64).unwrap_or(99));
                list
            } else {
                let mut map: HashMap<i64, Value> = HashMap::new();
                for id in 1..=6i64 {
                    let (hex, col_zh, _) =
                        PIN_GROUP_PRESET_COLORS[((id - 1) as usize) % PIN_GROUP_PRESET_COLORS.len()];
                    map.insert(
                        id,
                        json!({
                            "id": id,
                            "count": 0,
                            "shortLabel": format!("G{id}"),
                            "fullLabel": i18n::tr_zh_fmt_str(
                                "分组 {{id}} ({{color}})",
                                &[("id", &id.to_string()), ("color", &i18n::tr_zh_str(col_zh))],
                            ),
                            "customName": "",
                            "customColorHex": "",
                            "defaultColorHex": hex,
                            "colorHex": hex,
                            "hasCustomization": false
                        }),
                    );
                }
                if let Some(arr) = self.pin_group_state.get("groups").and_then(Value::as_array) {
                    for g in arr {
                        if let Some(id) = g.get("id").and_then(Value::as_i64) {
                            map.insert(id, g.clone());
                        }
                    }
                }
                let mut list: Vec<Value> = map.into_values().collect();
                list.sort_by_key(|g| g.get("id").and_then(Value::as_i64).unwrap_or(99));
                list
            }
        };

        let used_group_ids: HashSet<i64> = catalog_entries
            .iter()
            .filter_map(|g| g.get("id").and_then(Value::as_i64))
            .collect();
        let next_free_group_id = (1..=max_group_id).find(|id| !used_group_ids.contains(id));
        let any_group_customized = catalog_entries.iter().any(|g| {
            g.get("hasCustomization")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || g.get("customName")
                    .and_then(Value::as_str)
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
                || g.get("customColorHex")
                    .and_then(Value::as_str)
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
                || g.get("id").and_then(Value::as_i64).unwrap_or(0) > 6
        });

        let pin_hex_inp = self.get_or_create_input(
            "pin-grp-hex-input",
            &i18n::tr_zh_str("自定义 HEX（如 #0EA5E9）"),
            window,
            cx,
        );
        let editing_gid = self.editing_pin_group_id;
        let region_history_key = self
            .domains
            .get("capture")
            .and_then(|c| c.get("regionHistoryKey"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("R")
            .to_string();

        let regions_open = reg_editor_open
            || self.ui_flags.get("cap_regions_open").copied().unwrap_or(false);
        let pin_groups_open = editing_gid.is_some()
            || self.ui_flags.get("cap_pin_groups_open").copied().unwrap_or(false);
        let regions_badge = fmt_bilingual(
            "{{total}} 个选区 · {{pinned}} 置顶",
            "{{total}} regions · {{pinned}} pinned",
            &[
                ("total", &total_regions.to_string()),
                ("pinned", &pinned_regions.to_string()),
            ],
        );
        let pin_groups_badge = fmt_bilingual(
            "{{count}}/{{max}} 组 · {{pins}} 张贴图",
            "{{count}}/{{max}} groups · {{pins}} pins",
            &[
                ("count", &catalog_entries.len().to_string()),
                ("max", &max_group_id.to_string()),
                ("pins", &total_pins.to_string()),
            ],
        );

        let regions_body = regions_open.then(|| {
            v_flex()
                .w_full()
                .min_w_0()
                .p(px(16.0))
                .gap(px(12.0))
                .child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_fmt_str("共 {{total_regions}} 个选区 · 已置顶 {{pinned_regions}} 个 · 截图时按 {{region_history_key}} 键可一键轮换复用", &[("total_regions", &format!("{}", total_regions)), ("pinned_regions", &format!("{}", pinned_regions)), ("region_history_key", &region_history_key.to_string())])),
                        )
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .flex_wrap()
                                .child(
                                    std_button(
                                        "reg-add-fixed-btn",
                                        i18n::tr_zh_str("新增固定选区"),
                                        BTN_H_COMPACT,
                                    )
                                    .primary()
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click({
                                            let n_inp = reg_name_inp.clone();
                                            let x_inp = reg_x_inp.clone();
                                            let y_inp = reg_y_inp.clone();
                                            let w_inp = reg_w_inp.clone();
                                            let h_inp = reg_h_inp.clone();
                                            cx.listener(move |this, _, window, cx| {
                                                let (cx0, cy0, cw, ch) =
                                                    centered_region_rect(1280, 720);
                                                this.ui_strings
                                                    .insert("cap_reg_edit_id".into(), String::new());
                                                this.ui_flags
                                                    .insert("cap_reg_edit_pinned".into(), true);
                                                this.ui_flags
                                                    .insert("cap_reg_editor_open".into(), true);
                                                n_inp.update(cx, |s, cx| s.set_value("", window, cx));
                                                x_inp.update(cx, |s, cx| {
                                                    s.set_value(cx0.to_string(), window, cx)
                                                });
                                                y_inp.update(cx, |s, cx| {
                                                    s.set_value(cy0.to_string(), window, cx)
                                                });
                                                w_inp.update(cx, |s, cx| {
                                                    s.set_value(cw.to_string(), window, cx)
                                                });
                                                h_inp.update(cx, |s, cx| {
                                                    s.set_value(ch.to_string(), window, cx)
                                                });
                                                cx.notify();
                                            })
                                        }),
                                    )
                                    .child(
                                        std_button(
                                            "reg-clear-unpinned",
                                            i18n::tr_zh_str("清空未置顶"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .disabled(unpinned_regions == 0)
                                        .icon(t3k_btn_icon("trash-2"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "capture.clearRegionHistory",
                                                json!({ "includePinned": false }),
                                                i18n::tr_zh_str("已清理所有未置顶的历史截图选区"),
                                                "capture",
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    // 内嵌新建 / 编辑固定选区表单
                    .when(reg_editor_open, |col| {
                        let is_edit = !reg_edit_id.is_empty();
                        let n_save = reg_name_inp.clone();
                        let x_save = reg_x_inp.clone();
                        let y_save = reg_y_inp.clone();
                        let w_save = reg_w_inp.clone();
                        let h_save = reg_h_inp.clone();
                        col.child(
                            v_flex()
                                .p(px(14.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(if is_edit {
                                                    i18n::tr_zh_str("编辑固定选区像素坐标")
                                                } else {
                                                    i18n::tr_zh_str("新建固定截图选区")
                                                }),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh_str("置顶固定")),
                                                )
                                                .child(
                                                    Switch::new("cap-reg-pin-sw")
                                                        .checked(reg_edit_pinned)
                                                        .on_change(cx.listener(
                                                            |this, checked, _, cx| {
                                                                this.ui_flags.insert(
                                                                    "cap_reg_edit_pinned".into(),
                                                                    *checked,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        ),
                                )
                                // 4 档自动居中分辨率预设
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("自动居中预设：")),
                                        )
                                        .children(REGION_QUICK_PRESETS.iter().enumerate().map(
                                            |(pi, (lbl, pw, ph))| {
                                                let x_p = reg_x_inp.clone();
                                                let y_p = reg_y_inp.clone();
                                                let w_p = reg_w_inp.clone();
                                                let h_p = reg_h_inp.clone();
                                                let pw = *pw;
                                                let ph = *ph;
                                                std_button(
                                                    SharedString::from(format!("reg-pre-{pi}")),
                                                    *lbl,
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .on_click(cx.listener(move |_, _, window, cx| {
                                                    let (cx0, cy0, sw, sh) =
                                                        centered_region_rect(pw, ph);
                                                    x_p.update(cx, |s, cx| {
                                                        s.set_value(cx0.to_string(), window, cx)
                                                    });
                                                    y_p.update(cx, |s, cx| {
                                                        s.set_value(cy0.to_string(), window, cx)
                                                    });
                                                    w_p.update(cx, |s, cx| {
                                                        s.set_value(sw.to_string(), window, cx)
                                                    });
                                                    h_p.update(cx, |s, cx| {
                                                        s.set_value(sh.to_string(), window, cx)
                                                    });
                                                    cx.notify();
                                                }))
                                            },
                                        )),
                                )
                                // 5 字段表单：名称 + X / Y / W / H
                                .child(
                                    v_flex()
                                        .gap(px(8.0))
                                        .child(
                                            div().w_full().child(
                                                t3k_input(&reg_name_inp, BTN_H_STANDARD).cleanable(true),
                                            ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(8.0))
                                                .flex_wrap()
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("左上 X (px)")),
                                                        )
                                                        .child(t3k_input(&reg_x_inp, BTN_H_STANDARD)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("左上 Y (px)")),
                                                        )
                                                        .child(t3k_input(&reg_y_inp, BTN_H_STANDARD)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("宽度 W (>=4)")),
                                                        )
                                                        .child(t3k_input(&reg_w_inp, BTN_H_STANDARD)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("高度 H (>=4)")),
                                                        )
                                                        .child(t3k_input(&reg_h_inp, BTN_H_STANDARD)),
                                                ),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .justify_end()
                                        .gap(px(6.0))
                                        .child(
                                            std_button("reg-form-cancel", i18n::tr_zh_str("取消"), BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_flags
                                                        .insert("cap_reg_editor_open".into(), false);
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            std_button("reg-form-save", i18n::tr_zh_str("保存选区"), BTN_H_COMPACT)
                                                .primary()
                                                .icon(t3k_btn_icon("check"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let name =
                                                        n_save.read(cx).value().trim().to_string();
                                                    let x_v =
                                                        x_save.read(cx).value().trim().parse::<i64>();
                                                    let y_v =
                                                        y_save.read(cx).value().trim().parse::<i64>();
                                                    let w_v =
                                                        w_save.read(cx).value().trim().parse::<i64>();
                                                    let h_v =
                                                        h_save.read(cx).value().trim().parse::<i64>();
                                                    let (Ok(x), Ok(y), Ok(w), Ok(h)) =
                                                        (x_v, y_v, w_v, h_v)
                                                    else {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("请输入有效的整数坐标与宽高（W、H 需 >= 4）"),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    };
                                                    if w < 4 || h < 4 {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("选区宽度与高度不得小于 4 像素"),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let eid = this
                                                        .ui_strings
                                                        .get("cap_reg_edit_id")
                                                        .cloned()
                                                        .unwrap_or_default();
                                                    let pinned = this
                                                        .ui_flags
                                                        .get("cap_reg_edit_pinned")
                                                        .copied()
                                                        .unwrap_or(true);
                                                    let payload = json!({
                                                        "id": eid,
                                                        "name": name,
                                                        "l": x,
                                                        "t": y,
                                                        "r": x + w,
                                                        "b": y + h,
                                                        "pinned": pinned,
                                                    });
                                                    this.call_rpc_media_cb(
                                                        "capture.upsertRegionHistory",
                                                        payload,
                                                        6000,
                                                        window,
                                                        cx,
                                                        |view, resp, _, cx| {
                                                            let ok = resp
                                                                .get("success")
                                                                .and_then(Value::as_bool)
                                                                .unwrap_or(true);
                                                            if !ok {
                                                                let err = resp
                                                                    .get("error")
                                                                    .and_then(Value::as_str)
                                                                    .map(friendly_backend_error)
                                                                    .unwrap_or_else(|| i18n::tr_zh_str("保存选区失败"));
                                                                view.toast_text = Some((err, true));
                                                                return;
                                                            }
                                                            if let Some(arr) = resp
                                                                .get("items")
                                                                .or_else(|| resp.get("regions"))
                                                                .and_then(Value::as_array)
                                                            {
                                                                view.saved_regions = arr.clone();
                                                            }
                                                            view.ui_flags.insert(
                                                                "cap_reg_editor_open".into(),
                                                                false,
                                                            );
                                                            view.toast_text = Some((
                                                                i18n::tr_zh_str("已保存固定截图选区"),
                                                                false,
                                                            ));
                                                            view.fetch_domain_for_page("capture", cx);
                                                        },
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    // 全量选区列表（零截断）
                    .child(if regions_snapshot.is_empty() {
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("暂无已记忆选区；点击右上角「新增固定选区」手动创建，或完成区域截图后自动记录"))
                            .into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(regions_snapshot.into_iter().enumerate().map(|(idx, reg)| {
                                let rid = reg
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let raw_name = reg
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let display_name = if raw_name.is_empty() {
                                    i18n::tr_zh_fmt_str("历史选区 #{{index}}", &[("index", &format!("{}", idx + 1))])
                                } else {
                                    raw_name.clone()
                                };
                                let pinned =
                                    reg.get("pinned").and_then(Value::as_bool).unwrap_or(false);
                                let l = reg.get("l").and_then(Value::as_i64).unwrap_or(0);
                                let t = reg.get("t").and_then(Value::as_i64).unwrap_or(0);
                                let w = match reg.get("r").and_then(Value::as_i64) {
                                    Some(r) => (r - l).max(0),
                                    None => reg.get("width").and_then(Value::as_i64).unwrap_or(0),
                                };
                                let h = match reg.get("b").and_then(Value::as_i64) {
                                    Some(b) => (b - t).max(0),
                                    None => reg.get("height").and_then(Value::as_i64).unwrap_or(0),
                                };

                                let rid_run = rid.clone();
                                let rid_pin = rid.clone();
                                let rid_edit = rid.clone();
                                let rid_del = rid.clone();
                                let n_ed = reg_name_inp.clone();
                                let x_ed = reg_x_inp.clone();
                                let y_ed = reg_y_inp.clone();
                                let w_ed = reg_w_inp.clone();
                                let h_ed = reg_h_inp.clone();

                                let dim_text = format!("{w} × {h} px");
                                let pos_text = format!("({l}, {t})");

                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .min_h(px(38.0))
                                    .px(px(6.0))
                                    .py(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(inline_code_pill(format!("#{}", idx + 1), pal))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .max_w(px(240.0))
                                                    .child(truncated_text_with_tooltip(
                                                        SharedString::from(format!("reg-name-{idx}")),
                                                        display_name,
                                                        12.8,
                                                        FontWeight::MEDIUM,
                                                        pal.text_primary,
                                                    )),
                                            )
                                            .when(pinned, |r| {
                                                r.child(
                                                    h_dir()
                                                        .flex_shrink_0()
                                                        .px(px(8.0))
                                                        .py(px(1.5))
                                                        .rounded(px(999.0))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .gap(px(4.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("pin", 11.0)
                                                                .flex_shrink_0()
                                                                .text_color(pal.accent_text),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .whitespace_nowrap()
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("已置顶")),
                                                        ),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .max_w(px(140.0))
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "reg-dim-{idx}"
                                                            )),
                                                            dim_text,
                                                            11.8,
                                                            FontWeight::MEDIUM,
                                                            pal.text_secondary,
                                                        )
                                                        .font_family(cached_mono_font_family()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .max_w(px(140.0))
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "reg-pos-{idx}"
                                                            )),
                                                            pos_text,
                                                            11.8,
                                                            FontWeight::MEDIUM,
                                                            pal.text_secondary,
                                                        )
                                                        .font_family(cached_mono_font_family()),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(5.0))
                                            .items_center()
                                            .flex_wrap()
                                            // 复截按钮（窄屏绝不隐藏！）
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("reg-run-{idx}")),
                                                    i18n::tr_zh_str("复截"),
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .icon(t3k_btn_icon("camera"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "capture.triggerWithRegion",
                                                        json!({ "id": rid_run }),
                                                        i18n::tr_zh_str("已按该选区拉起截图"),
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("reg-pin-{idx}")),
                                                    if pinned { i18n::tr_zh_str("取消置顶") } else { i18n::tr_zh_str("置顶") },
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.setRegionPinned",
                                                        json!({ "id": rid_pin, "pinned": !pinned }),
                                                        if !pinned {
                                                            i18n::tr_zh_str("已将该选区置顶固定")
                                                        } else {
                                                            i18n::tr_zh_str("已取消选区置顶")
                                                        },
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("reg-ed-{idx}")),
                                                    "pencil",
                                                    i18n::tr_zh_str("编辑选区名称与像素坐标"),
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.ui_strings.insert(
                                                        "cap_reg_edit_id".into(),
                                                        rid_edit.clone(),
                                                    );
                                                    this.ui_flags.insert(
                                                        "cap_reg_edit_pinned".into(),
                                                        pinned,
                                                    );
                                                    this.ui_flags.insert(
                                                        "cap_reg_editor_open".into(),
                                                        true,
                                                    );
                                                    n_ed.update(cx, |s, cx| {
                                                        s.set_value(raw_name.clone(), window, cx)
                                                    });
                                                    x_ed.update(cx, |s, cx| {
                                                        s.set_value(l.to_string(), window, cx)
                                                    });
                                                    y_ed.update(cx, |s, cx| {
                                                        s.set_value(t.to_string(), window, cx)
                                                    });
                                                    w_ed.update(cx, |s, cx| {
                                                        s.set_value(w.max(4).to_string(), window, cx)
                                                    });
                                                    h_ed.update(cx, |s, cx| {
                                                        s.set_value(h.max(4).to_string(), window, cx)
                                                    });
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                media_flat_trash_button(
                                                    SharedString::from(format!("reg-del-{idx}")),
                                                    i18n::tr_zh_str("删除选区"),
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.deleteRegion",
                                                        json!({ "id": rid_del }),
                                                        i18n::tr_zh_str("已删除该历史选区"),
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    })
                    .into_any_element()
        });

        let pin_groups_body = pin_groups_open.then(|| {
            v_flex()
                .w_full()
                .min_w_0()
                .p(px(16.0))
                .gap(px(12.0))
                .child(
                    h_dir()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .gap(px(5.0))
                                .flex_wrap()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_fmt_str("当前屏幕贴图 {{total_pins}} 张（未分组 {{ungrouped}}）·", &[("total_pins", &format!("{}", total_pins)), ("ungrouped", &format!("{}", ungrouped))])),
                                            )
                                            .child(kbd_combo("Ctrl+1~9", pal))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("分配分组 ·")),
                                            )
                                            .child(kbd_combo("Alt+1~9", pal))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("筛选分组")),
                                            ),
                                )
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "pin-grp-add-slot",
                                            i18n::tr_zh_fmt_str("添加分组 (上限 {{max_group_id}})", &[("max_group_id", &format!("{}", max_group_id))]),
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .disabled(next_free_group_id.is_none())
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let Some(next_id) = next_free_group_id else {
                                                return;
                                            };
                                            let (hex, _, _) = PIN_GROUP_PRESET_COLORS
                                                [((next_id - 1) as usize)
                                                    % PIN_GROUP_PRESET_COLORS.len()];
                                            let name = i18n::tr_zh_fmt_str("分组 {{next_id}}", &[("next_id", &format!("{}", next_id))]);
                                            this.call_rpc_media_cb(
                                                "capture.pinGroupControl",
                                                json!({
                                                    "updateGroupMeta": {
                                                        "id": next_id,
                                                        "name": name,
                                                        "colorHex": hex,
                                                        "ensureCreated": true
                                                    }
                                                }),
                                                5000,
                                                window,
                                                cx,
                                                move |view, resp, _, cx| {
                                                    if resp.is_object() {
                                                        view.pin_group_state = resp;
                                                    }
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_fmt_str("已添加贴图分组 #{{next_id}}", &[("next_id", &format!("{}", next_id))]),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("capture", cx);
                                                },
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button("pin-grp-arrange", i18n::tr_zh_str("整理贴图"), BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("layout-grid"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "capture.pinGroupControl",
                                                    json!({ "arrangeAll": true }),
                                                    i18n::tr_zh_str("已按网格整齐排列全部贴图"),
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button(
                                            "pin-grp-hide",
                                            if all_hidden { i18n::tr_zh_str("恢复显示") } else { i18n::tr_zh_str("隐藏全部") },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "capture.pinGroupControl",
                                                json!({ "toggleHideAll": true }),
                                                i18n::tr_zh_str("已切换全部贴图显隐状态"),
                                                "capture",
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button("pin-grp-reset-all", i18n::tr_zh_str("全部重置"), BTN_H_COMPACT)
                                            .outline()
                                            .disabled(!any_group_customized)
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.editing_pin_group_id = None;
                                                this.call_rpc_media_cb(
                                                    "capture.pinGroupControl",
                                                    json!({ "resetAllGroupMeta": true }),
                                                    5000,
                                                    window,
                                                    cx,
                                                    |view, resp, _, cx| {
                                                        if resp.is_object() {
                                                            view.pin_group_state = resp;
                                                        }
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_str("已将全部贴图分组名称与配色重置为默认"),
                                                            false,
                                                        ));
                                                        view.fetch_domain_for_page("capture", cx);
                                                    },
                                                );
                                            })),
                                    ),
                            ),
                    )
                    // 选中分组的改名与自由 HEX 精调面板
                    .when_some(editing_gid, |col, gid| {
                        let hex_inp_apply = pin_hex_inp.clone();
                        col.child(
                            v_flex()
                                .p(px(12.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.accent_border)
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(i18n::tr_zh_fmt_str("正在编辑分组 #{{gid}}（自定义名称与任意 HEX 色值）", &[("gid", &format!("{}", gid))])),
                                        )
                                        .child(
                                            std_button("pin-grp-ed-close", i18n::tr_zh_str("收起"), BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.editing_pin_group_id = None;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                        .gap(px(8.0))
                                        .child(
                                            h_dir()
                                                .flex_1()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    div().flex_1().min_w_0().child(
                                                        t3k_input(self.lazy_input(super::LazyInputSlot::PinGroupName), BTN_H_STANDARD)
                                                            .cleanable(true),
                                                    ),
                                                )
                                                .child(
                                                    std_button(
                                                        "pin-grp-save-name",
                                                        i18n::tr_zh_str("保存名称"),
                                                        BTN_H_STANDARD,
                                                    )
                                                    .primary()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            let name = this
                                                                .lazy_input(super::LazyInputSlot::PinGroupName)
                                                                .read(cx)
                                                                .value()
                                                                .trim()
                                                                .chars()
                                                                .take(24)
                                                                .collect::<String>();
                                                            this.call_rpc_media_cb(
                                                                "capture.pinGroupControl",
                                                                json!({
                                                                    "updateGroupMeta": {
                                                                        "id": gid,
                                                                        "name": name
                                                                    }
                                                                }),
                                                                5000,
                                                                window,
                                                                cx,
                                                                move |view, resp, _, cx| {
                                                                    if resp.is_object() {
                                                                        view.pin_group_state = resp;
                                                                    }
                                                                    view.editing_pin_group_id = None;
                                                                    view.toast_text = Some((
                                                                        i18n::tr_zh_fmt_str("已更新贴图分组 #{{gid}} 名称", &[("gid", &format!("{}", gid))]),
                                                                        false,
                                                                    ));
                                                                    view.fetch_domain_for_page(
                                                                        "capture", cx,
                                                                    );
                                                                },
                                                            );
                                                        },
                                                    )),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .min_w(px(142.0))
                                                        .child(t3k_input(&pin_hex_inp, BTN_H_STANDARD)),
                                                )
                                                .child(
                                                    std_button(
                                                        "pin-grp-apply-hex",
                                                        i18n::tr_zh_str("应用 HEX 色值"),
                                                        BTN_H_STANDARD,
                                                    )
                                                    .outline()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            let raw_hex = hex_inp_apply
                                                                .read(cx)
                                                                .value()
                                                                .trim()
                                                                .to_string();
                                                            let Some(parsed) =
                                                                parse_hex_color(&raw_hex)
                                                            else {
                                                                this.toast_text = Some((
                                                                    i18n::tr_zh_str("请输入合法的 6 位 HEX 色值（例如 #0EA5E9）"),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            };
                                                            let norm = format!("#{parsed:06X}");
                                                            this.call_rpc_media_cb(
                                                                "capture.pinGroupControl",
                                                                json!({
                                                                    "updateGroupMeta": {
                                                                        "id": gid,
                                                                        "colorHex": norm
                                                                    }
                                                                }),
                                                                5000,
                                                                window,
                                                                cx,
                                                                move |view, resp, _, cx| {
                                                                    if resp.is_object() {
                                                                        view.pin_group_state = resp;
                                                                    }
                                                                    view.toast_text = Some((
                                                                        i18n::tr_zh_fmt_str("已将分组 #{{gid}} 配色设为 {{norm}}", &[("gid", &format!("{}", gid)), ("norm", &norm.to_string())]),
                                                                        false,
                                                                    ));
                                                                    view.fetch_domain_for_page(
                                                                        "capture", cx,
                                                                    );
                                                                },
                                                            );
                                                        },
                                                    )),
                                                ),
                                        ),
                                ),
                        )
                    })
                    // 全量 1..=32 分组列表（彻底移除 .take(16) 硬截断！）
                    .child(
                        v_flex()
                            .child(flat_divider(pal))
                            .children(catalog_entries.into_iter().enumerate().map(|(idx, g)| {
                                let gid = g.get("id").and_then(Value::as_i64).unwrap_or(1);
                                let cnt = g.get("count").and_then(Value::as_i64).unwrap_or(0);
                                let custom_name = g
                                    .get("customName")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let short_label = g
                                    .get("shortLabel")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.trim().is_empty())
                                    .map(String::from)
                                    .unwrap_or_else(|| format!("G{gid}"));
                                let preview_label = if custom_name.is_empty() {
                                    short_label
                                } else {
                                    custom_name.clone()
                                };
                                let color_hex_str = g
                                    .get("colorHex")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or_else(|| {
                                        PIN_GROUP_PRESET_COLORS[((gid.max(1) - 1) as usize)
                                            % PIN_GROUP_PRESET_COLORS.len()]
                                        .0
                                    })
                                    .to_ascii_uppercase();
                                let col_u32 =
                                    parse_hex_color(&color_hex_str).unwrap_or(pal.accent_hex);
                                let is_custom = g
                                    .get("hasCustomization")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false)
                                    || !custom_name.is_empty()
                                    || g.get("customColorHex")
                                        .and_then(Value::as_str)
                                        .map(|s| !s.trim().is_empty())
                                        .unwrap_or(false);
                                let is_editing_row = editing_gid == Some(gid);
                                let custom_name_for_ed = custom_name.clone();
                                let hex_for_ed = color_hex_str.clone();
                                let hex_inp_row = pin_hex_inp.clone();

                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(6.0))
                                    .py(px(7.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .when(is_editing_row, |r| r.bg(pal.accent_soft))
                                    .hover(move |s| {
                                        s.bg(if is_editing_row {
                                            pal.accent_soft
                                        } else {
                                            pal.wash
                                        })
                                    })
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    // 左侧：颜色预览胶囊 + 贴图数 + Ctrl+N 徽标
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                h_dir()
                                                    .min_w_0()
                                                    .max_w(px(220.0))
                                                    .h(px(26.0))
                                                    .px(px(9.0))
                                                    .rounded(px(99.0))
                                                    .bg(hex_alpha(
                                                        col_u32,
                                                        if pal.dark { 0x26 } else { 0x16 },
                                                    ))
                                                    .border_1()
                                                    .border_color(hex_alpha(col_u32, 0x80))
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .size(px(8.0))
                                                            .rounded(px(99.0))
                                                            .bg(crate::theme_bridge::calibrated_rgb(col_u32)),
                                                    )
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "pg-lbl-{gid}"
                                                            )),
                                                            preview_label,
                                                            12.2,
                                                            FontWeight::SEMIBOLD,
                                                            pal.text_primary,
                                                        ),
                                                    )
                                                    .when(cnt > 0, |c| {
                                                        c.child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px(px(5.0))
                                                                .rounded(px(99.0))
                                                                .bg(pal.surface_bg)
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(i18n::tr_zh_fmt_str("{{cnt}} 张", &[("cnt", &format!("{}", cnt))])),
                                                        )
                                                    }),
                                            )
                                            .when(gid <= 9, |r| {
                                                r.child(kbd_combo(&format!("Ctrl+{gid}"), pal))
                                            })
                                            .child(inline_code_pill(color_hex_str.clone(), pal)),
                                    )
                                    // 右侧：12 色预设圆点 + 改名/自定义 HEX + 单组重置 + 解散
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(5.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                h_dir().gap(px(3.5)).items_center().children(
                                                    PIN_GROUP_PRESET_COLORS.iter().enumerate().map(
                                                        |(ci, (phex, pname, pu32))| {
                                                            let active = color_hex_str
                                                                .eq_ignore_ascii_case(phex);
                                                            let phex_s = (*phex).to_string();
                                                            let tip = format!("{} ({})", i18n::tr_zh_str(pname), ltr_isolate(phex));
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "pg-sw-{gid}-{ci}"
                                                                )))
                                                                .size(px(18.0))
                                                                .rounded(px(99.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .when(active, |d| {
                                                                    d.border_2()
                                                                        .border_color(pal.text_primary)
                                                                })
                                                                .when(!active, |d| {
                                                                    d.border_1().border_color(
                                                                        gpui_kit::transparent_black(),
                                                                    )
                                                                })
                                                                .tooltip(move |w, cx| {
                                                                    Tooltip::new(tip.clone())
                                                                        .build(w, cx)
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        let hx = phex_s.clone();
                                                                        this.call_rpc_media_cb(
                                                                            "capture.pinGroupControl",
                                                                            json!({
                                                                                "updateGroupMeta": {
                                                                                    "id": gid,
                                                                                    "colorHex": hx
                                                                                }
                                                                            }),
                                                                            5000,
                                                                            window,
                                                                            cx,
                                                                            move |view, resp, _, cx| {
                                                                                if resp.is_object() {
                                                                                    view.pin_group_state = resp;
                                                                                }
                                                                                view.fetch_domain_for_page("capture", cx);
                                                                            },
                                                                        );
                                                                    },
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .size(px(12.0))
                                                                        .rounded(px(99.0))
                                                                        .bg(crate::theme_bridge::calibrated_rgb(*pu32)),
                                                                )
                                                        },
                                                    ),
                                                ),
                                            )
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("pg-ren-{gid}")),
                                                    "pencil",
                                                    i18n::tr_zh_str("改名与自定义 HEX 色值"),
                                                    24.0,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.editing_pin_group_id = Some(gid);
                                                    this.lazy_input(super::LazyInputSlot::PinGroupName).update(
                                                        cx,
                                                        |s, cx| {
                                                            s.set_value(
                                                                custom_name_for_ed.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        },
                                                    );
                                                    hex_inp_row.update(cx, |s, cx| {
                                                        s.set_value(hex_for_ed.clone(), window, cx)
                                                    });
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("pg-rst-{gid}")),
                                                    "rotate-ccw",
                                                    i18n::tr_zh_str("重置此分组名称与配色"),
                                                    24.0,
                                                )
                                                .disabled(!is_custom)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.call_rpc_media_cb(
                                                        "capture.pinGroupControl",
                                                        json!({ "resetGroupMeta": gid }),
                                                        5000,
                                                        window,
                                                        cx,
                                                        move |view, resp, _, cx| {
                                                            if resp.is_object() {
                                                                view.pin_group_state = resp;
                                                            }
                                                            view.toast_text = Some((
                                                                i18n::tr_zh_fmt_str("已重置贴图分组 #{{gid}} 为默认名称与配色", &[("gid", &format!("{}", gid))]),
                                                                false,
                                                            ));
                                                            view.fetch_domain_for_page(
                                                                "capture", cx,
                                                            );
                                                        },
                                                    );
                                                })),
                                            )
                                            .when(cnt > 0, |r| {
                                                r.child(
                                                    icon_button(
                                                        SharedString::from(format!("pg-dis-{gid}")),
                                                        "x",
                                                        i18n::tr_zh_str("解散此组内贴图归属"),
                                                        24.0,
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.invoke_host_action_and_refresh(
                                                                "capture.pinGroupControl",
                                                                json!({ "dissolveGroup": gid }),
                                                                i18n::tr_zh_fmt_str("已解散贴图分组 #{{gid}}", &[("gid", &format!("{}", gid))]),
                                                                "capture",
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                                )
                                            }),
                                    )
                            })),
                    )
                    .into_any_element()
        });

        v_flex()
            .gap(px(12.0))
            // 贴图缩放与折叠收起基点偏好（单一事实源 /capture/pinZoomAnchorMode，3 档单行分段器即时生效）
            .child(self.render_pin_zoom_anchor_card(pal, is_narrow, cx))
            // 低频高级管理工作台默认折叠为紧凑摘要条，释放首屏直显下方「贴图全局快捷键」与「贴图核心行为」
            .child(collapsible_section_card(
                "cap-regions-toggle",
                "scissors",
                i18n::tr_zh_str("固定选区与历史选区工作台"),
                Some(SharedString::from(fmt_bilingual(
                    "管理常用固定尺寸选区与近期历史选区，截图时按 {{key}} 键一键轮换复用",
                    "Manage pinned & recent capture regions; press {{key}} during capture to cycle",
                    &[("key", region_history_key.as_str())],
                ))),
                Some(SharedString::from(regions_badge)),
                regions_open,
                pal,
                cx.listener(|this, _, _, cx| {
                    let cur = this.ui_flags.get("cap_regions_open").copied().unwrap_or(false);
                    this.ui_flags.insert("cap_regions_open".into(), !cur);
                    if cur {
                        this.ui_flags.insert("cap_reg_editor_open".into(), false);
                    }
                    cx.notify();
                }),
                regions_body,
            ))
            .child(collapsible_section_card(
                "cap-pin-groups-toggle",
                "layers",
                i18n::t_or("", "贴图分组与调色盘工作台", "Pin Groups & Color Palette"),
                Some(i18n::t_or(
                    "",
                    "自定义最多 32 组贴图名称与高亮边框配色（Ctrl+1~9 分配 · Alt+1~9 筛选）",
                    "Customize up to 32 pin groups & border colors (Ctrl+1-9 assign · Alt+1-9 filter)",
                )),
                Some(SharedString::from(pin_groups_badge)),
                pin_groups_open,
                pal,
                cx.listener(|this, _, _, cx| {
                    let cur = this.ui_flags.get("cap_pin_groups_open").copied().unwrap_or(false);
                    this.ui_flags.insert("cap_pin_groups_open".into(), !cur);
                    if cur {
                        this.editing_pin_group_id = None;
                    }
                    cx.notify();
                }),
                pin_groups_body,
            ))
    }
}
