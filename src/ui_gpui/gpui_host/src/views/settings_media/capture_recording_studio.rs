// ─────────────────────────────────────────────────────────────────────────────
// settings_media/capture_recording_studio.rs — 3 模式录屏工作台与演播室运镜水印工作台
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 录屏音频增益 8 档预设 (0% ..= 200%, 步进 25%)
pub(super) const AUDIO_VOLUME_STEPS: &[i64] = &[0, 25, 50, 75, 100, 125, 150, 200];


/// 演播室运镜 3 档联动预设（对齐 CapturePage.tsx:1840-1874）
#[derive(Clone, Copy)]
pub(super) struct StudioZoomPreset {
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    factor: f64,
    pacing: f64,
    sensitivity: f64,
    spotlight_dim: f64,
    lock_hold: bool,
}

pub(super) const STUDIO_ZOOM_PRESETS: &[StudioZoomPreset] = &[
    StudioZoomPreset {
        id: "gentle",
        title: "轻柔舒缓 (Gentle)",
        subtitle: "1.32x 轻推进 · 柔和聚光暗角 · 稳态锁镜",
        factor: 1.32,
        pacing: 0.32,
        sensitivity: 0.32,
        spotlight_dim: 0.18,
        lock_hold: true,
    },
    StudioZoomPreset {
        id: "balanced",
        title: "均衡自然 (Balanced)",
        subtitle: "1.60x 标准推进 · 轻量聚光 · 日常讲解推荐",
        factor: 1.60,
        pacing: 0.55,
        sensitivity: 0.60,
        spotlight_dim: 0.10,
        lock_hold: true,
    },
    StudioZoomPreset {
        id: "dynamic",
        title: "动感聚焦 (Dynamic)",
        subtitle: "1.95x 强放大 · 灵敏跟随 · 全画幅高亮",
        factor: 1.95,
        pacing: 0.82,
        sensitivity: 0.88,
        spotlight_dim: 0.0,
        lock_hold: false,
    },
];

/// 截图与演播室视频水印 6 枚动态变量令牌
pub(super) const WATERMARK_TOKENS: &[(&str, &str)] = &[
    ("{user}", "用户名"),
    ("{host}", "主机名"),
    ("{ip}", "本机 IP"),
    ("{date}", "日期"),
    ("{time}", "时间"),
    ("\\n", "换行"),
];


pub(super) fn append_watermark_token(current: &str, token: &str) -> String {
    let cur = current.trim_end();
    if token == "\\n" {
        return if cur.is_empty() {
            "\\n".to_string()
        } else {
            format!("{cur}\\n")
        };
    }
    if cur.is_empty() {
        return token.to_string();
    }
    if cur.ends_with("\\n") || cur.ends_with('\n') {
        return format!("{cur}{token}");
    }
    if cur.ends_with("{date}") && token == "{time}" {
        return format!("{cur} {token}");
    }
    format!("{cur} · {token}")
}


pub(super) fn format_monitor_device_label(device: &str) -> String {
    let trimmed = device.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let upper = trimmed.to_ascii_uppercase();
    if let Some(pos) = upper.rfind("DISPLAY") {
        let digits = &trimmed[pos + 7..];
        if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            return format!("Display {digits}");
        }
    }
    trimmed.trim_start_matches(r"\\.\").to_string()
}


/// 识别音频设备是否为系统输出设备（兼容 systemAudio / isInput / direction 全字段）
pub(super) fn is_system_audio_device(dev: &Value) -> bool {
    if let Some(sa) = dev.get("systemAudio").and_then(Value::as_bool) {
        return sa;
    }
    if let Some(is_in) = dev.get("isInput").and_then(Value::as_bool) {
        return !is_in;
    }
    if let Some(dir) = dev.get("direction").and_then(Value::as_str) {
        let d = dir.trim().to_ascii_lowercase();
        if matches!(d.as_str(), "input" | "capture" | "mic" | "microphone") {
            return false;
        }
        if matches!(d.as_str(), "output" | "render" | "loopback" | "system") {
            return true;
        }
    }
    false
}


impl SettingsAppView {
    /// Tab 3 (`recording`): 3 模式硬件快录 + 硬件探测 + 双路音频设备选择与音量增益
    pub(super) fn render_capture_recording_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rec_dom = self.domains.get("recording");
        let rec_format = rec_dom
            .and_then(|v| v.get("format"))
            .and_then(Value::as_str)
            .unwrap_or("mp4_h264")
            .to_string();
        let rec_encoder_mode = rec_dom
            .and_then(|v| v.get("encoderMode"))
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string();
        let is_gif = rec_format.eq_ignore_ascii_case("gif");
        let cap_sys_audio = rec_dom
            .and_then(|v| v.get("captureSystemAudio"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let cap_mic_audio = rec_dom
            .and_then(|v| v.get("captureMicrophone"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let sys_dev_id = rec_dom
            .and_then(|v| v.get("systemAudioDeviceId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mic_dev_id = rec_dom
            .and_then(|v| v.get("microphoneDeviceId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let sys_vol = rec_dom
            .and_then(|v| v.get("systemAudioVolume"))
            .and_then(|n| n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)))
            .unwrap_or(100);
        let mic_vol = rec_dom
            .and_then(|v| v.get("microphoneVolume"))
            .and_then(|n| n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)))
            .unwrap_or(100);

        // 解析硬件能力与音频设备（兼容 systemAudio / isInput / direction 全字段）
        let backends = self
            .media_todo.rec_capabilities
            .get("captureBackends")
            .and_then(Value::as_array);
        let (backend_val, backend_sub) = if let Some(arr) = backends.filter(|a| !a.is_empty()) {
            let avail: Vec<&Value> = arr
                .iter()
                .filter(|b| b.get("available").and_then(Value::as_bool).unwrap_or(false))
                .collect();
            let best = avail
                .iter()
                .find(|b| b.get("accelerated").and_then(Value::as_bool).unwrap_or(false))
                .or_else(|| avail.first())
                .and_then(|b| {
                    b.get("name")
                        .or_else(|| b.get("id"))
                        .and_then(Value::as_str)
                })
                .unwrap_or("WGC / DXGI");
            let accel = avail
                .iter()
                .any(|b| b.get("accelerated").and_then(Value::as_bool).unwrap_or(false));
            (
                i18n::tr_zh_fmt_str("{{best}} ({{count}} 可用)", &[("best", &format!("{}", best)), ("count", &format!("{}", avail.len()))]),
                Some(if accel {
                    i18n::tr_zh_fmt_str("共探测 {{count}} 个采集通道 · 支持 GPU 加速", &[("count", &format!("{}", arr.len()))])
                } else {
                    i18n::tr_zh_fmt_str("共探测 {{count}} 个采集通道", &[("count", &format!("{}", arr.len()))])
                }),
            )
        } else {
            (
                i18n::tr_zh_str("自动探测 (WGC / DXGI)"),
                Some(i18n::tr_zh_str("联机后自动识别本机采集后端")),
            )
        };

        let encoders = self.media_todo.rec_capabilities.get("encoders").and_then(Value::as_array);
        let (enc_val, enc_sub) = if let Some(arr) = encoders.filter(|a| !a.is_empty()) {
            let hw_list: Vec<&str> = arr
                .iter()
                .filter(|e| e.get("hardware").and_then(Value::as_bool).unwrap_or(false))
                .filter_map(|e| {
                    e.get("name")
                        .or_else(|| e.get("format"))
                        .and_then(Value::as_str)
                })
                .collect();
            if !hw_list.is_empty() {
                (
                    i18n::tr_zh_fmt_str("{{v1}} ({{count}} 个硬件)", &[("v1", &format!("{}", hw_list[0])), ("count", &format!("{}", hw_list.len()))]),
                    Some(i18n::tr_zh_fmt_str("共 {{count}} 个可用视频编码器", &[("count", &format!("{}", arr.len()))])),
                )
            } else {
                let first = arr[0]
                    .get("name")
                    .or_else(|| arr[0].get("format"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| i18n::tr_zh_str("软件编码"));
                (
                    i18n::tr_zh_fmt_str("{{first}} ({{count}} 个可用)", &[("first", &format!("{}", first)), ("count", &format!("{}", arr.len()))]),
                    Some(i18n::tr_zh_str("当前环境使用 CPU 编码回退")),
                )
            }
        } else {
            (
                i18n::tr_zh_str("自动探测 (Media Foundation)"),
                Some(i18n::tr_zh_str("支持 H.264 / H.265 / WebM / GIF")),
            )
        };

        let mut sys_devices: Vec<(String, String, bool)> = Vec::new();
        let mut mic_devices: Vec<(String, String, bool)> = Vec::new();
        if let Some(arr) = self
            .media_todo.rec_capabilities
            .get("audioDevices")
            .and_then(Value::as_array)
        {
            for d in arr {
                let id = d.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                if id.is_empty() {
                    continue;
                }
                let name = d
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&id)
                    .to_string();
                let is_def = d
                    .get("defaultDevice")
                    .or_else(|| d.get("isDefault"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if is_system_audio_device(d) {
                    sys_devices.push((id, name, is_def));
                } else {
                    mic_devices.push((id, name, is_def));
                }
            }
        }
        let total_aud = sys_devices.len() + mic_devices.len();
        let (aud_val, aud_sub) = if total_aud > 0 {
            (
                i18n::tr_zh_fmt_str("共 {{total_aud}} 台设备", &[("total_aud", &format!("{}", total_aud))]),
                Some(i18n::tr_zh_fmt_str("系统输出 {{count}} 台 · 麦克风 {{count_2}} 台", &[("count", &format!("{}", sys_devices.len())), ("count_2", &format!("{}", mic_devices.len()))])),
            )
        } else {
            (
                i18n::tr_zh_str("0 台设备"),
                Some(i18n::tr_zh_str("点击右上角重新探测音频设备")),
            )
        };
        let aud_val_badge = aud_val.clone();

        // 组装设备选项芯片（含默认设备 + 实测设备 + 已断开兜底）
        let mut sys_opts: Vec<(String, String)> = vec![(String::new(), i18n::tr_zh_str("默认输出设备"))];
        for (id, name, is_def) in &sys_devices {
            let lbl = if *is_def {
                i18n::tr_zh_fmt_str("{{name}} · 当前默认", &[("name", &format!("{}", name))])
            } else {
                name.clone()
            };
            sys_opts.push((id.clone(), lbl));
        }
        if !sys_dev_id.is_empty() && !sys_devices.iter().any(|(id, _, _)| id == &sys_dev_id) {
            sys_opts.push((sys_dev_id.clone(), i18n::tr_zh_str("已断开设备（原选定）")));
        }

        let mut mic_opts: Vec<(String, String)> = vec![(String::new(), i18n::tr_zh_str("默认麦克风"))];
        for (id, name, is_def) in &mic_devices {
            let lbl = if *is_def {
                i18n::tr_zh_fmt_str("{{name}} · 当前默认", &[("name", &format!("{}", name))])
            } else {
                name.clone()
            };
            mic_opts.push((id.clone(), lbl));
        }
        if !mic_dev_id.is_empty() && !mic_devices.iter().any(|(id, _, _)| id == &mic_dev_id) {
            mic_opts.push((mic_dev_id.clone(), i18n::tr_zh_str("已断开麦克风（原选定）")));
        }

        v_flex()
            .gap(px(14.0))
            // ── 卡片 1：3 模式硬件快录卡 ──────────────────────────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(11.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("video", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("3 模式硬件加速快速录屏")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("支持自由区域、WGC 防遮挡单窗锁定或全屏录制，点击立即进入录屏准备态")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .children(
                                [
                                    (
                                        "region",
                                        i18n::tr_zh_str("区域录屏"),
                                        i18n::tr_zh_str("自由框选任意屏幕区域与比例"),
                                        "scissors",
                                        true,
                                    ),
                                    (
                                        "window",
                                        i18n::tr_zh_str("窗口录屏 (WGC 防遮挡)"),
                                        i18n::tr_zh_str("仅录制目标窗口，其他弹窗遮挡不入镜"),
                                        "app-window",
                                        false,
                                    ),
                                    (
                                        "fullscreen",
                                        i18n::tr_zh_str("全屏录屏"),
                                        i18n::tr_zh_str("高帧率硬件编码录制整块显示器"),
                                        "monitor",
                                        false,
                                    ),
                                ]
                                .into_iter()
                                .map(|(mode, title, desc, icon_name, is_accent)| {
                                    let title_toast = title.clone();
                                    v_flex()
                                        .id(SharedString::from(format!("rec-mode-{mode}")))
                                        .flex_1()
                                        .p(px(13.0))
                                        .rounded(px(R_CARD))
                                        .bg(if is_accent {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_elevated
                                        })
                                        .border_1()
                                        .border_color(if is_accent {
                                            pal.accent_border
                                        } else {
                                            pal.border_subtle
                                        })
                                        .hover(move |s| {
                                            s.bg(pal.wash).border_color(pal.border_strong)
                                        })
                                        .cursor_pointer()
                                        .gap(px(5.0))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let title_cb = title_toast.clone();
                                            this.call_rpc_media_cb(
                                                "recording.startOverlay",
                                                json!({ "mode": mode }),
                                                5000,
                                                window,
                                                cx,
                                                move |view, resp, _, _| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    let err = resp
                                                        .get("error")
                                                        .and_then(Value::as_str)
                                                        .unwrap_or("");
                                                    if !ok {
                                                        if err == "recording_already_active" {
                                                            view.toast_text = Some((
                                                                i18n::tr_zh_str("当前已有录屏正在进行中，请先停止后再发起新录制"),
                                                                false,
                                                            ));
                                                        } else {
                                                            view.toast_text = Some((
                                                                friendly_backend_error(err),
                                                                true,
                                                            ));
                                                        }
                                                    } else {
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_fmt_str(
                                                                "已启动「{{name}}」录制浮层",
                                                                &[("name", &title_cb)],
                                                            ),
                                                            false,
                                                        ));
                                                    }
                                                },
                                            );
                                        }))
                                        .child(
                                            h_dir()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    h_dir()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg(icon_name, 15.0).text_color(
                                                                if is_accent {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_secondary
                                                                },
                                                            ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(title),
                                                        ),
                                                )
                                                .child(
                                                    lucide_svg("play", 13.0)
                                                        .text_color(pal.text_muted),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(desc),
                                        )
                                }),
                            ),
                    ),
            )
            // ── 卡片 2：双路音频设备选择与音量增益工作台（仅对应声道开启时展开设备与增益） ──
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("music", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("双路音频设备选择与音量增益")),
                                    ),
                            )
                            .child(status_pill(
                                if is_gif {
                                    pal.warning
                                } else if cap_sys_audio || cap_mic_audio {
                                    pal.success
                                } else {
                                    pal.text_muted
                                },
                                if is_gif {
                                    i18n::tr_zh_str("GIF 模式不含音轨")
                                } else if cap_sys_audio && cap_mic_audio {
                                    i18n::tr_zh_str("系统声音 + 麦克风已开启")
                                } else if cap_sys_audio {
                                    i18n::tr_zh_str("系统声音已开启 · 麦克风未启用")
                                } else if cap_mic_audio {
                                    i18n::tr_zh_str("麦克风已开启 · 系统声音未启用")
                                } else {
                                    i18n::tr_zh_str("双路音频均未启用")
                                },
                                pal,
                            )),
                    )
                    .when(is_gif, |col| {
                        col.child(notice_banner(
                            "info",
                            pal.warning,
                            i18n::tr_zh_str("当前选择 GIF 动图格式，不含音轨"),
                            i18n::tr_zh_str("当前选择 GIF 动图格式，不含音轨；切换至 MP4 / WebM 后可启用系统声音与麦克风。"),
                            pal,
                        ))
                    })
                    .when(!is_gif, |col| {
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(12.0))
                                // 通道 1：系统声音（开关联动，关闭时折叠全部设备与 8 档增益按钮）
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .items_center()
                                                .justify_between()
                                                .flex_wrap()
                                                .gap(px(8.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(2.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(i18n::t_or("", "录制系统声音", "Capture System Audio")),
                                                        )
                                                        .when(!cap_sys_audio, |v| {
                                                            v.child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child(i18n::t_or(
                                                                        "",
                                                                        "系统声音已关闭，开启后可选择输出设备与调节增益",
                                                                        "System audio is off. Enable to pick output device and gain.",
                                                                    )),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    Switch::new("rec-sys-audio-inline-sw")
                                                        .checked(cap_sys_audio)
                                                        .on_change(cx.listener(|this, next, _, cx| {
                                                            let dom = this
                                                                .domains
                                                                .entry("recording".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "captureSystemAudio", json!(*next));
                                                            this.invoke_host_action_and_refresh(
                                                                "recording.updateSettings",
                                                                json!({ "captureSystemAudio": *next }),
                                                                if *next {
                                                                    i18n::t_or_str("", "已开启录制系统声音", "Enabled system audio capture")
                                                                } else {
                                                                    i18n::t_or_str("", "已关闭录制系统声音", "Disabled system audio capture")
                                                                },
                                                                "capture",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        )
                                        .when(cap_sys_audio, |inner| {
                                            inner
                                                .child(
                                                    h_dir().w_full().min_w_0().gap(px(6.0)).flex_wrap().children(
                                                        sys_opts.into_iter().enumerate().map(|(i, (id, lbl))| {
                                                            let active = sys_dev_id == id;
                                                            let next_id = id.clone();
                                                            selectable_chip(
                                                                SharedString::from(format!("rec-sys-dev-{i}")),
                                                                lbl,
                                                                active,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let dom = this
                                                                    .domains
                                                                    .entry("recording".to_string())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "systemAudioDeviceId",
                                                                    json!(next_id),
                                                                );
                                                                this.invoke_host_action_and_refresh(
                                                                    "recording.updateSettings",
                                                                    json!({ "systemAudioDeviceId": next_id }),
                                                                    i18n::tr_zh_str("已更新系统声音录制设备"),
                                                                    "capture",
                                                                    cx,
                                                                );
                                                            }))
                                                        }),
                                                    ),
                                                )
                                                .child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("系统声音增益：")),
                                                        )
                                                        .children(AUDIO_VOLUME_STEPS.iter().map(|&vol| {
                                                            let active = sys_vol == vol;
                                                            selectable_chip(
                                                                SharedString::from(format!("rec-sys-vol-{vol}")),
                                                                format!("{vol}%"),
                                                                active,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let dom = this
                                                                    .domains
                                                                    .entry("recording".to_string())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "systemAudioVolume",
                                                                    json!(vol),
                                                                );
                                                                this.invoke_host_action_and_refresh(
                                                                    "recording.updateSettings",
                                                                    json!({ "systemAudioVolume": vol }),
                                                                    i18n::tr_zh_fmt_str("系统声音增益已设为 {{vol}}%", &[("vol", &format!("{}", vol))]),
                                                                    "capture",
                                                                    cx,
                                                                );
                                                            }))
                                                        })),
                                                )
                                        }),
                                )
                                .child(flat_divider(pal))
                                // 通道 2：麦克风输入（开关联动，关闭时折叠全部设备与 8 档增益按钮）
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .items_center()
                                                .justify_between()
                                                .flex_wrap()
                                                .gap(px(8.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(2.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(i18n::t_or("", "录制麦克风声音", "Capture Microphone")),
                                                        )
                                                        .when(!cap_mic_audio, |v| {
                                                            v.child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child(i18n::t_or(
                                                                        "",
                                                                        "麦克风未开启，开启后可选择输入设备与调节增益",
                                                                        "Microphone is off. Enable to pick input device and gain.",
                                                                    )),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    Switch::new("rec-mic-audio-inline-sw")
                                                        .checked(cap_mic_audio)
                                                        .on_change(cx.listener(|this, next, _, cx| {
                                                            let dom = this
                                                                .domains
                                                                .entry("recording".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "captureMicrophone", json!(*next));
                                                            this.invoke_host_action_and_refresh(
                                                                "recording.updateSettings",
                                                                json!({ "captureMicrophone": *next }),
                                                                if *next {
                                                                    i18n::t_or_str("", "已开启录制麦克风声音", "Enabled microphone capture")
                                                                } else {
                                                                    i18n::t_or_str("", "已关闭录制麦克风声音", "Disabled microphone capture")
                                                                },
                                                                "capture",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        )
                                        .when(cap_mic_audio, |inner| {
                                            inner
                                                .child(
                                                    h_dir().w_full().min_w_0().gap(px(6.0)).flex_wrap().children(
                                                        mic_opts.into_iter().enumerate().map(|(i, (id, lbl))| {
                                                            let active = mic_dev_id == id;
                                                            let next_id = id.clone();
                                                            selectable_chip(
                                                                SharedString::from(format!("rec-mic-dev-{i}")),
                                                                lbl,
                                                                active,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let dom = this
                                                                    .domains
                                                                    .entry("recording".to_string())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "microphoneDeviceId",
                                                                    json!(next_id),
                                                                );
                                                                this.invoke_host_action_and_refresh(
                                                                    "recording.updateSettings",
                                                                    json!({ "microphoneDeviceId": next_id }),
                                                                    i18n::tr_zh_str("已更新麦克风录制设备"),
                                                                    "capture",
                                                                    cx,
                                                                );
                                                            }))
                                                        }),
                                                    ),
                                                )
                                                .child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("麦克风增益：")),
                                                        )
                                                        .children(AUDIO_VOLUME_STEPS.iter().map(|&vol| {
                                                            let active = mic_vol == vol;
                                                            selectable_chip(
                                                                SharedString::from(format!("rec-mic-vol-{vol}")),
                                                                format!("{vol}%"),
                                                                active,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let dom = this
                                                                    .domains
                                                                    .entry("recording".to_string())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "microphoneVolume",
                                                                    json!(vol),
                                                                );
                                                                this.invoke_host_action_and_refresh(
                                                                    "recording.updateSettings",
                                                                    json!({ "microphoneVolume": vol }),
                                                                    i18n::tr_zh_fmt_str("麦克风增益已设为 {{vol}}%", &[("vol", &format!("{}", vol))]),
                                                                    "capture",
                                                                    cx,
                                                                );
                                                            }))
                                                        })),
                                                )
                                        }),
                                ),
                        )
                    }),
            )
            // ── 卡片 4：视频编码器策略与硬件探测缓存 ─────────────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(section_heading(i18n::tr_zh_str("视频编码器策略"), pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("自动优先硬件加速并在异常时记忆跳过；仅软件可实现零等待秒开")),
                                    ),
                            )
                            .child(
                                std_button("rec-reset-enc-cache", i18n::tr_zh_str("重新检测硬件编码器"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw").text_start_dir())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "recording.resetEncoderCache",
                                            json!({}),
                                            i18n::tr_zh_str("已清除编码器缓存，下次录屏将重新检测"),
                                            "capture",
                                            cx,
                                        );
                                        this.fetch_rpc_into(
                                            "_rec_caps",
                                            "recording.getCapabilities",
                                            json!({}),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        h_dir().w_full().min_w_0().gap(px(6.0)).flex_wrap().children(
                            [
                                ("auto", i18n::tr_zh_str("自动（推荐）")),
                                ("hardware", i18n::tr_zh_str("仅硬件")),
                                ("software", i18n::tr_zh_str("仅软件")),
                            ]
                            .into_iter()
                            .map(|(mode_id, mode_label)| {
                                let active = rec_encoder_mode == mode_id;
                                selectable_chip(
                                    SharedString::from(format!("rec-enc-mode-{mode_id}")),
                                    mode_label,
                                    active,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let dom = this
                                        .domains
                                        .entry("recording".to_string())
                                        .or_insert_with(|| json!({}));
                                    write_dotted_value(dom, "encoderMode", json!(mode_id));
                                    this.invoke_host_action_and_refresh(
                                        "recording.updateSettings",
                                        json!({ "encoderMode": mode_id }),
                                        i18n::tr_zh_str("已切换编码器策略"),
                                        "capture",
                                        cx,
                                    );
                                }))
                            }),
                        ),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("提示：MP4 (H.265) 需显卡硬件编码支持；当前内置软编为 libx264 (H.264)")),
                    ),
            )
            // ── 卡片 4：录制引擎诊断（高级）默认折叠，且彻底修复硬件通道名称截断 ──
            .child({
                let diag_open = self
                    .ui_flags
                    .get("rec_engine_diag_open")
                    .copied()
                    .unwrap_or(false);
                let render_diag_cell = |label: String, val: String, sub: Option<String>, highlight: bool| {
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .p(px(12.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .items_start_dir()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(label),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .line_height(crate::typography::lh_body_px())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if highlight { pal.accent_text } else { pal.text_primary })
                                .child(val),
                        )
                        .when_some(sub, |c, s| {
                            c.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .line_height(crate::typography::lh_caption_px())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(s),
                            )
                        })
                };
                let diag_body = diag_open.then(|| {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(px(16.0))
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or(
                                            "",
                                            "实时采集管线、硬件编码器与 WASAPI 音频设备探测详情",
                                            "Live capture backends, hardware encoders & WASAPI audio devices",
                                        )),
                                )
                                .child(
                                    std_button("rec-refresh-caps", i18n::tr_zh_str("重新探测硬件"), BTN_H_COMPACT)
                                        .outline()
                                        .icon(t3k_btn_icon("refresh-cw").text_start_dir())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.fetch_rpc_into(
                                                "_rec_caps",
                                                "recording.getCapabilities",
                                                json!({}),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .w_full()
                                .min_w_0()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row_dir())
                                .gap(px(10.0))
                                .child(render_diag_cell(i18n::tr_zh_str("画面采集后端"), backend_val, backend_sub, true))
                                .child(render_diag_cell(i18n::tr_zh_str("硬件视频编码器"), enc_val, enc_sub, false))
                                .child(render_diag_cell(i18n::tr_zh_str("音频采集设备"), aud_val, aud_sub, false)),
                        )
                        .into_any_element()
                });
                collapsible_section_card(
                    "rec-engine-diag-toggle",
                    "cpu",
                    i18n::t_or("", "录制引擎诊断（高级）", "Recording Engine Diagnostics (Advanced)"),
                    Some(i18n::t_or(
                        "",
                        "查看 DXGI / WGC 采集管线、硬件视频编码器与音频设备探测状态",
                        "Inspect DXGI / WGC capture pipeline, hardware video encoders & audio devices",
                    )),
                    Some(SharedString::from(aud_val_badge)),
                    diag_open,
                    pal,
                    cx.listener(|this, _, _, cx| {
                        let cur = this.ui_flags.get("rec_engine_diag_open").copied().unwrap_or(false);
                        this.ui_flags.insert("rec_engine_diag_open".into(), !cur);
                        cx.notify();
                    }),
                    diag_body,
                )
            })
    }

    /// Tab 4 (`studio`): 演播室运镜 3 预设 + 截图与视频完整水印选图/变量令牌/一键同步
    pub(super) fn render_capture_studio_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cap_dom = self.domains.get("capture");
        let rec_dom = self.domains.get("recording");

        let cur_zoom = rec_dom
            .and_then(|v| v.get("studioZoomFactor"))
            .and_then(Value::as_f64)
            .unwrap_or(1.32);
        let cur_pacing = rec_dom
            .and_then(|v| v.get("studioZoomPacing"))
            .and_then(Value::as_f64)
            .unwrap_or(0.32);
        let cur_sens = rec_dom
            .and_then(|v| v.get("studioZoomSensitivity"))
            .and_then(Value::as_f64)
            .unwrap_or(0.32);
        let cur_dim = rec_dom
            .and_then(|v| v.get("studioFocusSpotlightDim"))
            .and_then(Value::as_f64)
            .unwrap_or(0.18);
        let cur_lock = rec_dom
            .and_then(|v| v.get("studioLockCameraHold"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let cap_wm_enabled = cap_dom
            .and_then(|v| v.get("watermarkEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cap_wm_forced = cap_dom
            .and_then(|v| v.get("watermarkPolicyForced"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cap_wm_img = cap_dom
            .and_then(|v| v.get("watermarkImagePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let cap_wm_text = cap_dom
            .and_then(|v| v.get("watermarkText"))
            .and_then(Value::as_str)
            .unwrap_or("{user} · {host} · {date} {time}")
            .to_string();

        let rec_wm_enabled = rec_dom
            .and_then(|v| v.get("studioWatermarkEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let rec_wm_forced = rec_dom
            .and_then(|v| v.get("studioWatermarkPolicyForced"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let rec_wm_img = rec_dom
            .and_then(|v| v.get("studioWatermarkImagePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let rec_wm_text = rec_dom
            .and_then(|v| v.get("studioWatermarkText"))
            .and_then(Value::as_str)
            .unwrap_or("{user} · {date}")
            .to_string();
        let cap_wm_open = self
            .ui_flags
            .get("stu_cap_wm_tools_open")
            .copied()
            .unwrap_or(cap_wm_enabled || cap_wm_forced);
        let rec_wm_open = self
            .ui_flags
            .get("stu_rec_wm_tools_open")
            .copied()
            .unwrap_or(rec_wm_enabled || rec_wm_forced);

        v_flex()
            .gap(px(14.0))
            // ── 卡片 1：演播室运镜强度 3 档联动预设 ──────────────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(11.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("sparkles", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("演播室自动运镜强度预设（5 参数一键联动）")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("一次性同步调节放大倍率、推进节奏、触发灵敏度、聚光暗角与稳态锁镜策略")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .children(STUDIO_ZOOM_PRESETS.iter().map(|preset| {
                                let active = (cur_zoom - preset.factor).abs() <= 0.045
                                    && (cur_pacing - preset.pacing).abs() <= 0.045
                                    && (cur_sens - preset.sensitivity).abs() <= 0.045
                                    && (cur_dim - preset.spotlight_dim).abs() <= 0.035
                                    && cur_lock == preset.lock_hold;
                                let p = *preset;
                                v_flex()
                                    .id(SharedString::from(format!("stu-preset-{}", p.id)))
                                    .flex_1()
                                    .p(px(13.0))
                                    .rounded(px(R_CARD))
                                    .bg(if active {
                                        pal.accent_soft
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border(px(if active { 1.5 } else { 1.0 }))
                                    .border_color(if active {
                                        pal.accent
                                    } else {
                                        pal.border_subtle
                                    })
                                    .hover(move |s| {
                                        s.bg(if active { pal.accent_soft } else { pal.wash })
                                    })
                                    .cursor_pointer()
                                    .gap(px(5.0))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let patch = json!({
                                            "studioZoomFactor": p.factor,
                                            "studioZoomPacing": p.pacing,
                                            "studioZoomSensitivity": p.sensitivity,
                                            "studioFocusSpotlightDim": p.spotlight_dim,
                                            "studioLockCameraHold": p.lock_hold,
                                        });
                                        let dom = this
                                            .domains
                                            .entry("recording".to_string())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "studioZoomFactor", json!(p.factor));
                                        write_dotted_value(dom, "studioZoomPacing", json!(p.pacing));
                                        write_dotted_value(
                                            dom,
                                            "studioZoomSensitivity",
                                            json!(p.sensitivity),
                                        );
                                        write_dotted_value(
                                            dom,
                                            "studioFocusSpotlightDim",
                                            json!(p.spotlight_dim),
                                        );
                                        write_dotted_value(
                                            dom,
                                            "studioLockCameraHold",
                                            json!(p.lock_hold),
                                        );
                                        this.invoke_host_action_and_refresh(
                                            "recording.updateSettings",
                                            patch,
                                            i18n::tr_zh_fmt_str(
                                                "已应用演播室运镜预设：{{name}}",
                                                &[("name", &i18n::tr_zh_str(p.title))],
                                            ),
                                            "capture",
                                            cx,
                                        );
                                    }))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if active {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .child(i18n::tr_zh(p.title)),
                                            )
                                            .when(active, |r| {
                                                r.child(
                                                    lucide_svg("check", 14.0)
                                                        .text_color(pal.accent_text),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh(p.subtitle)),
                                    )
                            })),
                    ),
            )
            // ── 合并统一卡片 2：水印图片与变量快捷工具（截图水印 + 演播室视频水印按开关状态自动折叠/展开） ──
            .child(
                elevated_card(pal)
                    .child(
                        collapsible_section_header(
                            "stu-cap-wm-tools-toggle",
                            "shield",
                            i18n::tr_zh_str("截图水印图片与变量模板快捷工具"),
                            Some(i18n::t_or(
                                "",
                                "选择品牌图片水印或一键插入用户名、日期时间等动态变量；水印关闭时默认收起",
                                "Pick a watermark image or insert dynamic tokens; auto-collapsed when disabled",
                            )),
                            Some(if cap_wm_forced {
                                i18n::tr_zh("企业策略强制锁定")
                            } else if cap_wm_enabled {
                                i18n::tr_zh("已启用")
                            } else {
                                i18n::tr_zh("已关闭")
                            }),
                            cap_wm_open,
                            pal,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let cur = this
                                .ui_flags
                                .get("stu_cap_wm_tools_open")
                                .copied()
                                .unwrap_or(cap_wm_enabled || cap_wm_forced);
                            this.ui_flags.insert("stu_cap_wm_tools_open".into(), !cur);
                            cx.notify();
                        })),
                    )
                    .when(cap_wm_open, |card| {
                        card.child(flat_divider(pal)).child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(16.0))
                                .gap(px(10.0))
                                .when(cap_wm_forced, |col| {
                                    col.child(notice_banner(
                                        "lock",
                                        pal.warning,
                                        i18n::tr_zh_str("企业管理员水印策略已强制锁定"),
                                        i18n::tr_zh_str("截图水印的图片、模板、样式预览与合规参数已由企业管理员策略强制锁定，无法手动修改或清空。"),
                                        pal,
                                    ))
                                })
                                // 图片选择行
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(10.0))
                                        .when(cap_wm_forced, |v| v.opacity(0.56))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .items_center()
                                                .justify_between()
                                                .flex_wrap()
                                                .gap(px(8.0))
                                                .child(
                                                    h_dir()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .child(lucide_svg("image", 14.0).text_color(pal.text_muted))
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                "cap-wm-img-path",
                                                                if cap_wm_img.is_empty() {
                                                                    i18n::tr_zh_str("水印图片：尚未选择（图片水印模式下使用）")
                                                                } else {
                                                                    i18n::tr_zh_fmt_str("水印图片：{{cap_wm_img}}", &[("cap_wm_img", &format!("{}", cap_wm_img))])
                                                                },
                                                                12.2,
                                                                FontWeight::MEDIUM,
                                                                pal.text_secondary,
                                                            )
                                                            .flex_1(),
                                                        ),
                                                )
                                                .child(
                                                    h_dir()
                                                        .flex_shrink_0()
                                                        .gap(px(6.0))
                                                        .child(
                                                            std_button(
                                                                "cap-wm-pick-img",
                                                                i18n::tr_zh_str("选择水印图片"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .disabled(cap_wm_forced)
                                                            .icon(t3k_btn_icon("folder-open"))
                                                            .on_click(cx.listener(|this, _, window, cx| {
                                                                if this
                                                                    .domains
                                                                    .get("capture")
                                                                    .and_then(|c| c.get("watermarkPolicyForced"))
                                                                    .and_then(Value::as_bool)
                                                                    .unwrap_or(false)
                                                                {
                                                                    return;
                                                                }
                                                                this.call_rpc_media_cb(
                                                                    "capture.pickWatermarkImage",
                                                                    json!({}),
                                                                    120_000,
                                                                    window,
                                                                    cx,
                                                                    |view, resp, _, cx| {
                                                                        if resp
                                                                            .get("cancelled")
                                                                            .and_then(Value::as_bool)
                                                                            .unwrap_or(false)
                                                                        {
                                                                            return;
                                                                        }
                                                                        let path = resp
                                                                            .get("path")
                                                                            .and_then(Value::as_str)
                                                                            .or_else(|| resp.as_str())
                                                                            .map(str::trim)
                                                                            .unwrap_or("")
                                                                            .to_string();
                                                                        if path.is_empty() {
                                                                            let err = resp
                                                                                .get("error")
                                                                                .and_then(Value::as_str)
                                                                                .map(friendly_backend_error)
                                                                                .unwrap_or_else(|| i18n::tr_zh_str("未选择有效水印图片"));
                                                                            view.toast_text = Some((err, true));
                                                                            return;
                                                                        }
                                                                        let dom = view
                                                                            .domains
                                                                            .entry("capture".to_string())
                                                                            .or_insert_with(|| json!({}));
                                                                        write_dotted_value(
                                                                            dom,
                                                                            "watermarkImagePath",
                                                                            json!(path),
                                                                        );
                                                                        view.invoke_host_action_and_refresh(
                                                                            "capture.updateSettings",
                                                                            json!({ "watermarkImagePath": path }),
                                                                            i18n::tr_zh_str("已更新截图水印图片路径"),
                                                                            "capture",
                                                                            cx,
                                                                        );
                                                                    },
                                                                );
                                                            })),
                                                        )
                                                        .when(!cap_wm_img.is_empty(), |r| {
                                                            r.child(
                                                                std_button(
                                                                    "cap-wm-clr-img",
                                                                    i18n::tr_zh_str("清除"),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .ghost()
                                                                .flex_shrink_0()
                                                                .disabled(cap_wm_forced)
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    if this
                                                                        .domains
                                                                        .get("capture")
                                                                        .and_then(|c| {
                                                                            c.get("watermarkPolicyForced")
                                                                        })
                                                                        .and_then(Value::as_bool)
                                                                        .unwrap_or(false)
                                                                    {
                                                                        return;
                                                                    }
                                                                    let dom = this
                                                                        .domains
                                                                        .entry("capture".to_string())
                                                                        .or_insert_with(|| json!({}));
                                                                    write_dotted_value(
                                                                        dom,
                                                                        "watermarkImagePath",
                                                                        json!(""),
                                                                    );
                                                                    this.invoke_host_action_and_refresh(
                                                                        "capture.updateSettings",
                                                                        json!({ "watermarkImagePath": "" }),
                                                                        i18n::tr_zh_str("已清除截图水印图片"),
                                                                        "capture",
                                                                        cx,
                                                                    );
                                                                })),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .child(flat_divider(pal))
                                        // 6 变量令牌快捷追加 + 双行预设
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .child(
                                                    truncated_text_with_tooltip(
                                                        "cap-wm-tpl-preview",
                                                        i18n::tr_zh_fmt_str("当前模板：{{cap_wm_text}}", &[("cap_wm_text", &format!("{}", cap_wm_text))]),
                                                        12.0,
                                                        FontWeight::MEDIUM,
                                                        pal.text_muted,
                                                    )
                                                    .w_full(),
                                                )
                                                .child(
                                                    h_dir()
                                                        .gap(px(5.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .children(WATERMARK_TOKENS.iter().enumerate().map(
                                                            |(ti, (tok, label))| {
                                                                let cur_t = cap_wm_text.clone();
                                                                let tok_s = *tok;
                                                                std_button(
                                                                    SharedString::from(format!("cap-wm-tok-{ti}")),
                                                                    format!("{} {}", i18n::tr_zh_str(label), ltr_isolate(tok)),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .disabled(cap_wm_forced)
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        if this
                                                                            .domains
                                                                            .get("capture")
                                                                            .and_then(|c| {
                                                                                c.get("watermarkPolicyForced")
                                                                            })
                                                                            .and_then(Value::as_bool)
                                                                            .unwrap_or(false)
                                                                        {
                                                                            return;
                                                                        }
                                                                        let next = append_watermark_token(
                                                                            &cur_t, tok_s,
                                                                        );
                                                                        let dom = this
                                                                            .domains
                                                                            .entry("capture".to_string())
                                                                            .or_insert_with(|| json!({}));
                                                                        write_dotted_value(
                                                                            dom,
                                                                            "watermarkText",
                                                                            json!(next),
                                                                        );
                                                                        this.inputs.text_input_last_backend.insert(
                                                                            "stu-wm-text".into(),
                                                                            next.clone(),
                                                                        );
                                                                        if let Some(inp) = this
                                                                            .inputs.text_inputs
                                                                            .get("stu-wm-text")
                                                                            .cloned()
                                                                        {
                                                                            let v = next.clone();
                                                                            inp.update(cx, |s, cx| {
                                                                                s.set_value(v, window, cx)
                                                                            });
                                                                        }
                                                                        this.invoke_host_action_and_refresh(
                                                                            "capture.updateSettings",
                                                                            json!({ "watermarkText": next }),
                                                                            i18n::tr_zh_fmt_str("已插入水印令牌 {{tok_s}}", &[("tok_s", &format!("{}", tok_s))]),
                                                                            "capture",
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                            },
                                                        ))
                                                        .child(
                                                            std_button(
                                                                "cap-wm-dualline",
                                                                i18n::tr_zh_str("双行预设"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .disabled(cap_wm_forced)
                                                            .on_click(cx.listener(|this, _, window, cx| {
                                                                if this
                                                                    .domains
                                                                    .get("capture")
                                                                    .and_then(|c| c.get("watermarkPolicyForced"))
                                                                    .and_then(Value::as_bool)
                                                                    .unwrap_or(false)
                                                                {
                                                                    return;
                                                                }
                                                                let next = "{user}\\n{date} {time}".to_string();
                                                                let dom = this
                                                                    .domains
                                                                    .entry("capture".to_string())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "watermarkText",
                                                                    json!(next),
                                                                );
                                                                this.inputs.text_input_last_backend.insert(
                                                                    "stu-wm-text".into(),
                                                                    next.clone(),
                                                                );
                                                                if let Some(inp) = this
                                                                    .inputs.text_inputs
                                                                    .get("stu-wm-text")
                                                                    .cloned()
                                                                {
                                                                    let v = next.clone();
                                                                    inp.update(cx, |s, cx| {
                                                                        s.set_value(v, window, cx)
                                                                    });
                                                                }
                                                                this.invoke_host_action_and_refresh(
                                                                    "capture.updateSettings",
                                                                    json!({ "watermarkText": next }),
                                                                    i18n::tr_zh_str("已应用双行截图水印模板"),
                                                                    "capture",
                                                                    cx,
                                                                );
                                                            })),
                                                        ),
                                                ),
                                        ),
                                ),
                        )
                    })
                    .child(flat_divider(pal))
                    // 演播室视频水印折叠分区（同卡统一收口）
                    .child(
                        collapsible_section_header(
                            "stu-rec-wm-tools-toggle",
                            "film",
                            i18n::tr_zh_str("演播室视频水印图片与快捷同步"),
                            Some(i18n::t_or(
                                "",
                                "支持独立选图、变量模板或从截图水印一键同步；视频水印关闭时默认收起",
                                "Pick a video watermark image, insert tokens, or sync from screenshot watermark; collapsed when off",
                            )),
                            Some(if rec_wm_forced {
                                i18n::tr_zh("企业策略强制锁定")
                            } else if rec_wm_enabled {
                                i18n::tr_zh("已启用")
                            } else {
                                i18n::tr_zh("已关闭")
                            }),
                            rec_wm_open,
                            pal,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let cur = this
                                .ui_flags
                                .get("stu_rec_wm_tools_open")
                                .copied()
                                .unwrap_or(rec_wm_enabled || rec_wm_forced);
                            this.ui_flags.insert("stu_rec_wm_tools_open".into(), !cur);
                            cx.notify();
                        })),
                    )
                    .when(rec_wm_open, |card| {
                        card.child(flat_divider(pal)).child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(16.0))
                                .gap(px(10.0))
                                .when(!rec_wm_forced, |col| {
                                    col.child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_end()
                                            .child(
                                                std_button(
                                                    "stu-wm-sync-cap",
                                                    i18n::tr_zh_str("从截图水印一键同步"),
                                                    BTN_H_COMPACT,
                                                )
                                                .primary()
                                                .icon(t3k_btn_icon("repeat"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    let c = this.domains.get("capture");
                                                    let mode = c
                                                        .and_then(|v| v.get("watermarkMode"))
                                                        .and_then(Value::as_i64)
                                                        .unwrap_or(2);
                                                    let anchor = c
                                                        .and_then(|v| v.get("watermarkAnchor"))
                                                        .and_then(Value::as_i64)
                                                        .unwrap_or(3)
                                                        .clamp(0, 4);
                                                    let text = c
                                                        .and_then(|v| v.get("watermarkText"))
                                                        .and_then(Value::as_str)
                                                        .unwrap_or("{user} · {host} · {date} {time}")
                                                        .to_string();
                                                    let img_path = c
                                                        .and_then(|v| v.get("watermarkImagePath"))
                                                        .and_then(Value::as_str)
                                                        .unwrap_or("")
                                                        .to_string();
                                                    let scale = c
                                                        .and_then(|v| v.get("watermarkScale"))
                                                        .and_then(Value::as_f64)
                                                        .unwrap_or(1.0);
                                                    let opacity = c
                                                        .and_then(|v| v.get("watermarkOpacity"))
                                                        .and_then(Value::as_f64)
                                                        .unwrap_or(0.16);
                                                    let patch = json!({
                                                        "studioWatermarkEnabled": true,
                                                        "studioWatermarkMode": mode,
                                                        "studioWatermarkAnchor": anchor,
                                                        "studioWatermarkText": text,
                                                        "studioWatermarkImagePath": img_path,
                                                        "studioWatermarkScale": scale,
                                                        "studioWatermarkOpacity": opacity,
                                                    });
                                                    let rdom = this
                                                        .domains
                                                        .entry("recording".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        rdom,
                                                        "studioWatermarkEnabled",
                                                        json!(true),
                                                    );
                                                    write_dotted_value(rdom, "studioWatermarkMode", json!(mode));
                                                    write_dotted_value(
                                                        rdom,
                                                        "studioWatermarkAnchor",
                                                        json!(anchor),
                                                    );
                                                    write_dotted_value(rdom, "studioWatermarkText", json!(text));
                                                    write_dotted_value(
                                                        rdom,
                                                        "studioWatermarkImagePath",
                                                        json!(img_path),
                                                    );
                                                    write_dotted_value(
                                                        rdom,
                                                        "studioWatermarkScale",
                                                        json!(scale),
                                                    );
                                                    write_dotted_value(
                                                        rdom,
                                                        "studioWatermarkOpacity",
                                                        json!(opacity),
                                                    );
                                                    this.inputs.text_input_last_backend
                                                        .insert("stu-wm-rec-text".into(), text.clone());
                                                    if let Some(inp) =
                                                        this.inputs.text_inputs.get("stu-wm-rec-text").cloned()
                                                    {
                                                        let v = text.clone();
                                                        inp.update(cx, |s, cx| s.set_value(v, window, cx));
                                                    }
                                                    this.invoke_host_action_and_refresh(
                                                        "recording.updateSettings",
                                                        patch,
                                                        i18n::tr_zh_str("已将截图水印的形态、位置、模板、图片、缩放与透明度同步至演播室视频"),
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                                })
                                .when(rec_wm_forced, |col| {
                                    col.child(notice_banner(
                                        "lock",
                                        pal.warning,
                                        i18n::tr_zh_str("企业管理员视频水印策略已强制锁定"),
                                        i18n::tr_zh_str("当前演播室视频水印受企业合规策略强制保护，已锁定无法手动更改。"),
                                        pal,
                                    ))
                                })
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(8.0))
                                        .when(rec_wm_forced, |r| r.opacity(0.56))
                                        .child(
                                            h_dir()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(7.0))
                                                .items_center()
                                                .child(lucide_svg("image", 14.0).text_color(pal.text_muted))
                                                .child(
                                                    truncated_text_with_tooltip(
                                                        "stu-wm-img-path",
                                                        if rec_wm_img.is_empty() {
                                                            i18n::tr_zh_str("视频水印图片：尚未选择（图片水印模式下使用）")
                                                        } else {
                                                            i18n::tr_zh_fmt_str("视频水印图片：{{rec_wm_img}}", &[("rec_wm_img", &format!("{}", rec_wm_img))])
                                                        },
                                                        12.2,
                                                        FontWeight::MEDIUM,
                                                        pal.text_secondary,
                                                    )
                                                    .flex_1(),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .flex_shrink_0()
                                                .gap(px(6.0))
                                                .child(
                                                    std_button(
                                                        "stu-wm-pick-img",
                                                        i18n::tr_zh_str("选择水印图片"),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .flex_shrink_0()
                                                    .disabled(rec_wm_forced)
                                                    .icon(t3k_btn_icon("folder-open"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.call_rpc_media_cb(
                                                            "capture.pickWatermarkImage",
                                                            json!({}),
                                                            120_000,
                                                            window,
                                                            cx,
                                                            |view, resp, _, cx| {
                                                                if resp
                                                                    .get("cancelled")
                                                                    .and_then(Value::as_bool)
                                                                    .unwrap_or(false)
                                                                {
                                                                    return;
                                                                }
                                                                let path = resp
                                                                    .get("path")
                                                                    .and_then(Value::as_str)
                                                                    .or_else(|| resp.as_str())
                                                                    .map(str::trim)
                                                                    .unwrap_or("")
                                                                    .to_string();
                                                                if path.is_empty() {
                                                                    let err = resp
                                                                        .get("error")
                                                                        .and_then(Value::as_str)
                                                                        .map(friendly_backend_error)
                                                                        .unwrap_or_else(|| i18n::tr_zh_str("未选择有效水印图片"));
                                                                    view.toast_text = Some((err, true));
                                                                    return;
                                                                }
                                                                let dom = view
                                                                    .domains
                                                                    .entry("recording".to_string())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "studioWatermarkImagePath",
                                                                    json!(path),
                                                                );
                                                                view.invoke_host_action_and_refresh(
                                                                    "recording.updateSettings",
                                                                    json!({ "studioWatermarkImagePath": path }),
                                                                    i18n::tr_zh_str("已更新演播室视频水印图片"),
                                                                    "capture",
                                                                    cx,
                                                                );
                                                            },
                                                        );
                                                    })),
                                                )
                                                .when(!rec_wm_img.is_empty() && !rec_wm_forced, |r| {
                                                    r.child(
                                                        std_button("stu-wm-clr-img", i18n::tr_zh_str("清除"), BTN_H_COMPACT)
                                                            .ghost()
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                let dom = this
                                                                    .domains
                                                                    .entry("recording".to_string())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "studioWatermarkImagePath",
                                                                    json!(""),
                                                                );
                                                                this.invoke_host_action_and_refresh(
                                                                    "recording.updateSettings",
                                                                    json!({ "studioWatermarkImagePath": "" }),
                                                                    i18n::tr_zh_str("已清除演播室视频水印图片"),
                                                                    "capture",
                                                                    cx,
                                                                );
                                                            })),
                                                    )
                                                }),
                                        ),
                                )
                                .child(flat_divider(pal))
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .when(rec_wm_forced, |v| v.opacity(0.56))
                                        .child(
                                            truncated_text_with_tooltip(
                                                "stu-wm-tpl-preview",
                                                i18n::tr_zh_fmt_str("当前视频模板：{{rec_wm_text}}", &[("rec_wm_text", &format!("{}", rec_wm_text))]),
                                                12.0,
                                                FontWeight::MEDIUM,
                                                pal.text_muted,
                                            )
                                            .w_full(),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(5.0))
                                                .flex_wrap()
                                                .items_center()
                                                .children(WATERMARK_TOKENS.iter().enumerate().map(
                                                    |(ti, (tok, label))| {
                                                        let cur_t = rec_wm_text.clone();
                                                        let tok_s = *tok;
                                                        std_button(
                                                            SharedString::from(format!("stu-wm-tok-{ti}")),
                                                            format!("{} {}", i18n::tr_zh_str(label), ltr_isolate(tok)),
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .disabled(rec_wm_forced)
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            let next = append_watermark_token(&cur_t, tok_s);
                                                            let dom = this
                                                                .domains
                                                                .entry("recording".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "studioWatermarkText",
                                                                json!(next),
                                                            );
                                                            this.inputs.text_input_last_backend
                                                                .insert("stu-wm-rec-text".into(), next.clone());
                                                            if let Some(inp) =
                                                                this.inputs.text_inputs.get("stu-wm-rec-text").cloned()
                                                            {
                                                                let v = next.clone();
                                                                inp.update(cx, |s, cx| {
                                                                    s.set_value(v, window, cx)
                                                                });
                                                            }
                                                            this.invoke_host_action_and_refresh(
                                                                "recording.updateSettings",
                                                                json!({ "studioWatermarkText": next }),
                                                                i18n::tr_zh_fmt_str("已插入视频水印令牌 {{tok_s}}", &[("tok_s", &format!("{}", tok_s))]),
                                                                "capture",
                                                                cx,
                                                            );
                                                        }))
                                                    },
                                                ))
                                                .child(
                                                    std_button("stu-wm-dualline", i18n::tr_zh_str("双行预设"), BTN_H_COMPACT)
                                                        .outline()
                                                        .disabled(rec_wm_forced)
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            let next = "{user}\\n{date} {time}".to_string();
                                                            let dom = this
                                                                .domains
                                                                .entry("recording".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "studioWatermarkText",
                                                                json!(next),
                                                            );
                                                            this.inputs.text_input_last_backend
                                                                .insert("stu-wm-rec-text".into(), next.clone());
                                                            if let Some(inp) =
                                                                this.inputs.text_inputs.get("stu-wm-rec-text").cloned()
                                                            {
                                                                let v = next.clone();
                                                                inp.update(cx, |s, cx| {
                                                                    s.set_value(v, window, cx)
                                                                });
                                                            }
                                                            this.invoke_host_action_and_refresh(
                                                                "recording.updateSettings",
                                                                json!({ "studioWatermarkText": next }),
                                                                i18n::tr_zh_str("已应用双行视频水印模板"),
                                                                "capture",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        ),
                                ),
                        )
                    }),
            )
    }

}
