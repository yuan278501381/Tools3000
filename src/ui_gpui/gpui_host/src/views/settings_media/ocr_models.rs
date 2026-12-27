// ─────────────────────────────────────────────────────────────────────────────
// settings_media/ocr_models.rs — OCR 核心/修补/小语种离线模型包管理与 380ms 进度轮询
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// DeepOCR 4 个额外小语种识别包元数据
pub(super) struct ScriptPackMeta {
    id: &'static str,
    name: &'static str,
    desc: &'static str,
    est_bytes: u64,
}

pub(super) const OCR_SCRIPT_PACK_CATALOG: &[ScriptPackMeta] = &[
    ScriptPackMeta {
        id: "korean",
        name: "韩语扩展包 (Korean)",
        desc: "韩文 Hangul 与韩英混排高精度离线识别",
        est_bytes: 13_485_000,
    },
    ScriptPackMeta {
        id: "cyrillic",
        name: "俄语 / 西里尔文 (Cyrillic)",
        desc: "覆盖俄语、乌克兰语、保加利亚语等西里尔字母",
        est_bytes: 8_075_000,
    },
    ScriptPackMeta {
        id: "arabic",
        name: "阿拉伯语 (Arabic)",
        desc: "覆盖阿拉伯语、波斯语等从右至左连写文字",
        est_bytes: 8_022_000,
    },
    ScriptPackMeta {
        id: "thai",
        name: "泰语 (Thai)",
        desc: "泰文无空格连写与多层音调符号精准切分",
        est_bytes: 7_917_000,
    },
];


pub(super) fn format_download_speed(bytes_per_sec: u64) -> String {
    if bytes_per_sec <= 1024 {
        return String::new();
    }
    if bytes_per_sec >= 1024 * 1024 {
        format!("{:.1} MB/s", bytes_per_sec as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB/s", (bytes_per_sec as f64 / 1024.0).round() as u64)
    }
}

pub(super) fn format_transferred_mb(downloaded: u64, total: u64) -> String {
    let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
    if total > 0 && total >= downloaded {
        let total_mb = total as f64 / (1024.0 * 1024.0);
        format!("{dl_mb:.1} / {total_mb:.1} MB")
    } else {
        format!("{dl_mb:.1} MB")
    }
}

pub(super) fn format_pack_mb(bytes: u64) -> String {
    let mb = (bytes as f64 / (1024.0 * 1024.0)).max(0.1);
    format!("{mb:.1} MB")
}


/// 格式化 #250 OCR 安全 CPU 模式冷却剩余时间
pub(super) fn format_safe_cpu_cooldown_text(remaining_sec: u64) -> String {
    if remaining_sec >= 60 {
        let mins = remaining_sec.div_ceil(60);
        i18n::tr_zh_fmt_str("约 {{mins}} 分后自动恢复 GPU", &[("mins", &format!("{}", mins))])
    } else if remaining_sec > 0 {
        i18n::tr_zh_fmt_str("约 {{remaining_sec}} 秒后自动恢复 GPU", &[("remaining_sec", &format!("{}", remaining_sec))])
    } else {
        i18n::tr_zh_str("冷却已就绪，可立即恢复 GPU")
    }
}


impl SettingsAppView {
    /// 判断指定离线模型包的直链/导入抽屉是否应展开（用户显式切换优先，否则下载报错时自动默认展开）
    pub(super) fn is_offline_manifest_open(&self, pack_id: &str, auto_expand_on_error: bool) -> bool {
        match self
            .ui_strings
            .get(&format!("offline_manifest_open:{pack_id}"))
            .map(String::as_str)
        {
            Some("open") => true,
            Some("closed") => false,
            _ => auto_expand_on_error,
        }
    }

    pub(super) fn toggle_offline_manifest_open(
        &mut self,
        pack_id: &str,
        currently_open: bool,
        cx: &mut Context<Self>,
    ) {
        self.ui_strings.insert(
            format!("offline_manifest_open:{pack_id}"),
            if currently_open { "closed" } else { "open" }.to_string(),
        );
        cx.notify();
    }

    /// 构造并绑定离线模型手动下载直链 + 本地导入校验热重载面板（复用 ui_primitives 统一原语）
    pub(super) fn render_offline_pack_drawer(
        &self,
        id_prefix: &str,
        is_ai_inpaint: bool,
        pack: &OfflineModelPackSpec,
        is_narrow: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let weak_copy = cx.entity().downgrade();
        let weak_open_url = cx.entity().downgrade();
        let weak_copy_all = cx.entity().downgrade();
        let weak_import_files = cx.entity().downgrade();
        let weak_import_folder = cx.entity().downgrade();
        let weak_rescan = cx.entity().downgrade();
        let weak_open_dir = cx.entity().downgrade();

        let actions = OfflineModelPanelActions {
            on_copy_url: Rc::new(move |url, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(url));
                let _ = weak_copy.update(cx, |this, cx| {
                    this.toast_text = Some((i18n::tr_zh_str("已复制离线镜像直链至剪贴板"), false));
                    cx.notify();
                });
            }),
            on_open_url: Rc::new(move |url, _window, cx| {
                let _ = weak_open_url.update(cx, |this, cx| {
                    this.invoke_host_action(
                        "system.openUrl",
                        json!({ "url": url }),
                        i18n::tr_zh_str("已在默认浏览器打开模型直链"),
                        cx,
                    );
                });
            }),
            on_copy_all_urls: Rc::new(move |text, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                let _ = weak_copy_all.update(cx, |this, cx| {
                    this.toast_text = Some((i18n::tr_zh_str("已复制该模型包全部镜像直链至剪贴板"), false));
                    cx.notify();
                });
            }),
            on_import_files: Rc::new(move |window, cx| {
                let _ = weak_import_files.update(cx, |this, cx| {
                    this.run_offline_model_import(is_ai_inpaint, false, window, cx);
                });
            }),
            on_import_folder: Rc::new(move |window, cx| {
                let _ = weak_import_folder.update(cx, |this, cx| {
                    this.run_offline_model_import(is_ai_inpaint, true, window, cx);
                });
            }),
            on_rescan: Rc::new(move |window, cx| {
                let _ = weak_rescan.update(cx, |this, cx| {
                    this.run_offline_model_rescan(is_ai_inpaint, window, cx);
                });
            }),
            on_open_dir: Rc::new(move |dir, _window, cx| {
                let _ = weak_open_dir.update(cx, |this, cx| {
                    this.invoke_host_action(
                        "system.openFolder",
                        json!({ "path": dir }),
                        i18n::tr_zh_str("已打开离线模型存储目录"),
                        cx,
                    );
                });
            }),
        };

        offline_model_manifest_panel(id_prefix, pack, is_narrow, pal, actions)
    }

    pub(super) fn run_offline_model_import(
        &mut self,
        is_ai_inpaint: bool,
        pick_folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let method = if is_ai_inpaint {
            "capture.importAiInpaintModel"
        } else {
            "ocr.importOfflinePack"
        };
        let payload = if pick_folder {
            json!({ "pickFolder": true })
        } else {
            json!({})
        };
        self.call_rpc_media_cb(method, payload, 300_000, window, cx, move |view, resp, _, cx| {
            let cancelled = resp
                .get("cancelled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Some(st) = resp
                .get("modelStatus")
                .or_else(|| resp.get("status"))
                .cloned()
            {
                if is_ai_inpaint {
                    view.media_todo.inpaint_status = st;
                } else if let Some(obj) = view.media_todo.ocr_status.as_object_mut() {
                    obj.insert("modelStatus".into(), st);
                } else {
                    view.media_todo.ocr_status = json!({ "modelStatus": st });
                }
            }
            if cancelled {
                return;
            }
            let ok = resp.get("success").and_then(Value::as_bool).unwrap_or(false);
            if ok {
                let summary = resp
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let count = resp
                    .get("importedCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let msg = if is_ai_inpaint {
                    i18n::tr_zh_str("已校验并导入 MI-GAN AI 局部修补模型，热重载已就绪")
                } else if !summary.is_empty() {
                    i18n::tr_zh_fmt_str("离线模型导入成功：{{summary}}", &[("summary", &format!("{}", summary))])
                } else if count > 0 {
                    i18n::tr_zh_fmt_str("已校验并导入 {{count}} 个离线 OCR 模型文件并热重载就绪", &[("count", &format!("{}", count))])
                } else {
                    i18n::tr_zh_str("已校验并导入离线 OCR 模型包并热重载就绪")
                };
                view.toast_text = Some((msg, false));
                if is_ai_inpaint {
                    view.fetch_rpc_into("_inpaint_status", "capture.getAiInpaintStatus", json!({}), cx);
                } else {
                    view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                }
            } else {
                let err = resp
                    .get("error")
                    .and_then(Value::as_str)
                    .map(friendly_backend_error)
                    .unwrap_or_else(|| i18n::tr_zh_str("未找到有效的模型文件，请确认所选 .onnx 或 .zip 完整无损坏"));
                view.toast_text = Some((err, true));
            }
        });
    }

    pub(super) fn run_offline_model_rescan(
        &mut self,
        is_ai_inpaint: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let method = if is_ai_inpaint {
            "capture.rescanAiInpaintModel"
        } else {
            "ocr.rescanModels"
        };
        self.call_rpc_media_cb(method, json!({}), 15_000, window, cx, move |view, resp, _, cx| {
            if let Some(st) = resp
                .get("modelStatus")
                .or_else(|| resp.get("status"))
                .cloned()
            {
                if is_ai_inpaint {
                    view.media_todo.inpaint_status = st;
                } else if let Some(obj) = view.media_todo.ocr_status.as_object_mut() {
                    obj.insert("modelStatus".into(), st);
                } else {
                    view.media_todo.ocr_status = json!({ "modelStatus": st });
                }
            }
            if is_ai_inpaint {
                view.fetch_rpc_into("_inpaint_status", "capture.getAiInpaintStatus", json!({}), cx);
                view.toast_text = Some((i18n::tr_zh_str("已重新扫描 AI 修补模型目录并刷新就绪状态"), false));
            } else {
                view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                view.toast_text = Some((i18n::tr_zh_str("已重新扫描离线 OCR 模型目录并刷新就绪状态"), false));
            }
        });
    }

    /// #250 OCR GPU 自愈状态条：处于安全 CPU 保护模式时展示冷却倒计时与一键恢复 GPU 按钮
    pub(super) fn render_ocr_safe_cpu_banner(
        &self,
        id_suffix: &str,
        ms: &Value,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let safe_cpu = ms
            .get("safeCpuMode")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !safe_cpu {
            return None;
        }
        let cooldown_sec = ms
            .get("safeCpuCooldownRemainingSec")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let cooldown_txt = format_safe_cpu_cooldown_text(cooldown_sec);
        Some(
            notice_banner(
                "cpu",
                pal.warning,
                i18n::tr_zh_fmt_str("当前因推理超时/驱动保护处于安全 CPU 模式（{{cooldown_txt}}）", &[("cooldown_txt", &format!("{}", cooldown_txt))]),
                i18n::tr_zh_str("OCR 已自动切至稳态 CPU 推理保障识字不断流；排除显卡驱动或显存紧张问题后，可随时手动提前恢复 GPU 加速。"),
                pal,
            )
            .items_center()
            .child(
                std_button(
                    SharedString::from(format!("ocr-reset-safe-cpu-{id_suffix}")),
                    i18n::tr_zh_str("立即恢复 GPU 加速"),
                    BTN_H_COMPACT,
                )
                .primary()
                .flex_shrink_0()
                .icon(t3k_btn_icon("zap"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.call_rpc_media_cb(
                        "ocr.resetSafeCpuMode",
                        json!({}),
                        8000,
                        window,
                        cx,
                        |view, resp, _, cx| {
                            if let Some(st) = resp
                                .get("modelStatus")
                                .or_else(|| resp.get("status"))
                                .cloned()
                            {
                                if let Some(obj) = view.media_todo.ocr_status.as_object_mut() {
                                    obj.insert("modelStatus".into(), st);
                                } else {
                                    view.media_todo.ocr_status = json!({ "modelStatus": st });
                                }
                            }
                            view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                            view.toast_text = Some((
                                i18n::tr_zh_str("已解除安全 CPU 保护模式，下次识字将重新启用 GPU 加速"),
                                false,
                            ));
                        },
                    );
                })),
            ),
        )
    }

    /// 380ms 轻量 OCR 模型下载进度轮询（仅在下载期间存活，结束或取消即刻退出）
    pub(super) fn ensure_ocr_model_poll_running(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() || self.ui_flags.get("poll_ocr_active").copied().unwrap_or(false) {
            return;
        }
        self.ui_flags.insert("poll_ocr_active".into(), true);
        cx.spawn(async move |this, cx| {
            let mut saw_downloading = false;
            for tick in 0..2400u32 {
                cx.background_executor()
                    .timer(Duration::from_millis(380))
                    .await;
                let slot: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
                let slot_w = slot.clone();
                call_rpc("settings", "ocr.getModelStatus", json!({}), move |v| {
                    if let Ok(mut g) = slot_w.lock() {
                        *g = Some(v);
                    }
                });
                let mut resp = None;
                for _ in 0..25 {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    if let Some(v) = slot.lock().ok().and_then(|mut g| g.take()) {
                        resp = Some(v);
                        break;
                    }
                }
                let Some(next_ms) = resp else {
                    if this.upgrade().is_none() {
                        break;
                    }
                    continue;
                };
                let mut should_stop = false;
                let alive = this
                    .update(cx, |view, cx| {
                        let was_server = view
                            .media_todo.ocr_status
                            .get("modelStatus")
                            .unwrap_or(&view.media_todo.ocr_status)
                            .get("downloadingServer")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let was_script = view
                            .media_todo.ocr_status
                            .get("modelStatus")
                            .unwrap_or(&view.media_todo.ocr_status)
                            .get("downloadingScriptPack")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();

                        let downloading = next_ms
                            .get("downloading")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if downloading {
                            saw_downloading = true;
                        }
                        if let Some(obj) = view.media_todo.ocr_status.as_object_mut() {
                            obj.insert("modelStatus".into(), next_ms.clone());
                        } else {
                            view.media_todo.ocr_status = json!({ "modelStatus": next_ms.clone() });
                        }

                        if !downloading && (saw_downloading || tick >= 2) {
                            should_stop = true;
                            view.ui_flags.insert("poll_ocr_active".into(), false);
                            let err = next_ms
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if !err.is_empty() {
                                view.toast_text = Some((friendly_backend_error(err), true));
                            } else if !was_script.is_empty() {
                                view.toast_text = Some((i18n::tr_zh_str("小语种识别扩展包下载完成并已生效"), false));
                            } else if was_server
                                && next_ms
                                    .get("serverInstalled")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false)
                            {
                                view.toast_text = Some((i18n::tr_zh_str("PP-OCRv6 Server 精修模型下载完成"), false));
                            } else if next_ms
                                .get("installed")
                                .and_then(Value::as_bool)
                                .unwrap_or(false)
                            {
                                view.toast_text = Some((i18n::tr_zh_str("PP-OCRv6 离线识别模型下载完成并已就绪"), false));
                            }
                            view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                            view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !alive || should_stop {
                    break;
                }
            }
            let _ = this.update(cx, |view, _| {
                view.ui_flags.insert("poll_ocr_active".into(), false);
            });
        })
        .detach();
    }

    /// 380ms 轻量 AI 局部修补模型下载进度轮询
    pub(super) fn ensure_inpaint_model_poll_running(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected()
            || self
                .ui_flags
                .get("poll_inpaint_active")
                .copied()
                .unwrap_or(false)
        {
            return;
        }
        self.ui_flags.insert("poll_inpaint_active".into(), true);
        cx.spawn(async move |this, cx| {
            let mut saw_downloading = false;
            for tick in 0..2400u32 {
                cx.background_executor()
                    .timer(Duration::from_millis(380))
                    .await;
                let slot: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
                let slot_w = slot.clone();
                call_rpc(
                    "settings",
                    "capture.getInpaintModelStatus",
                    json!({}),
                    move |v| {
                        if let Ok(mut g) = slot_w.lock() {
                            *g = Some(v);
                        }
                    },
                );
                let mut resp = None;
                for _ in 0..25 {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    if let Some(v) = slot.lock().ok().and_then(|mut g| g.take()) {
                        resp = Some(v);
                        break;
                    }
                }
                let Some(next) = resp else {
                    if this.upgrade().is_none() {
                        break;
                    }
                    continue;
                };
                let mut should_stop = false;
                let alive = this
                    .update(cx, |view, cx| {
                        let downloading = next
                            .get("downloading")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if downloading {
                            saw_downloading = true;
                        }
                        view.media_todo.inpaint_status = next.clone();
                        if !downloading && (saw_downloading || tick >= 2) {
                            should_stop = true;
                            view.ui_flags.insert("poll_inpaint_active".into(), false);
                            let installed = next
                                .get("installed")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let err = next.get("error").and_then(Value::as_str).unwrap_or("");
                            if installed {
                                view.toast_text =
                                    Some((i18n::tr_zh_str("AI 局部修补模型 (migan_pipeline_v2.onnx) 已下载就绪"), false));
                            } else if !err.is_empty() {
                                view.toast_text = Some((friendly_backend_error(err), true));
                            }
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !alive || should_stop {
                    break;
                }
            }
            let _ = this.update(cx, |view, _| {
                view.ui_flags.insert("poll_inpaint_active".into(), false);
            });
        })
        .detach();
    }


    /// 通用模型下载实时进度条组件（真实比例条 + 阶段 + 镜像地址 Tooltip + MB/s）
    pub(super) fn render_model_download_progress(
        &self,
        id_tag: &str,
        ms: &Value,
        default_file: &str,
        pal: GpuiPalette,
    ) -> impl IntoElement {
        let pct = ms
            .get("progressPercent")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .clamp(0, 100);
        let dl_bytes = ms
            .get("downloadedBytes")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let total_bytes = ms.get("totalBytes").and_then(Value::as_u64).unwrap_or(0);
        let speed = ms
            .get("speedBytesPerSec")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let mirror_host = ms
            .get("activeMirrorHost")
            .or_else(|| ms.get("activeMirrorUrl"))
            .or_else(|| ms.get("downloadUrl"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let mirror_idx = ms.get("mirrorIndex").and_then(Value::as_i64).unwrap_or(0);
        let mirror_total = ms.get("mirrorTotal").and_then(Value::as_i64).unwrap_or(0);
        let phase = ms.get("phase").and_then(Value::as_str).unwrap_or("");
        let cur_file = ms
            .get("currentFile")
            .or_else(|| ms.get("modelFile"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_file);

        let stage_text = match phase {
            "probing" => i18n::tr_zh_str("正在探测最快可用镜像节点..."),
            "switching" => {
                if mirror_idx > 0 && mirror_total > 0 {
                    i18n::tr_zh_fmt_str("当前节点较慢，正在切换备用镜像 ({{mirror_idx}}/{{mirror_total}})...", &[("mirror_idx", &format!("{}", mirror_idx)), ("mirror_total", &format!("{}", mirror_total))])
                } else {
                    i18n::tr_zh_str("当前节点较慢，正在切换备用镜像...")
                }
            }
            "verifying" => i18n::tr_zh_str("正在校验离线模型完整性..."),
            _ => {
                if !cur_file.is_empty() {
                    i18n::tr_zh_fmt_str("正在下载：{{cur_file}}", &[("cur_file", &format!("{}", cur_file))])
                } else {
                    i18n::tr_zh_fmt_str("下载中 {{pct}}%", &[("pct", &format!("{}", pct))])
                }
            }
        };

        let left_label = if !mirror_host.is_empty() && !matches!(phase, "probing" | "verifying") {
            i18n::tr_zh_fmt_str("{{stage_text}} · 下载地址：{{mirror_host}}", &[("stage_text", &format!("{}", stage_text)), ("mirror_host", &format!("{}", mirror_host))])
        } else {
            stage_text
        };

        let mut right_parts: Vec<String> = Vec::new();
        if dl_bytes > 0 {
            right_parts.push(format_transferred_mb(dl_bytes, total_bytes));
        }
        if matches!(phase, "" | "downloading") {
            let sp = format_download_speed(speed);
            if !sp.is_empty() {
                right_parts.push(sp);
            }
        }
        right_parts.push(format!("{pct}%"));
        let right_label = right_parts.join(" · ");

        let frac = ((pct as f32) / 100.0).clamp(0.02, 1.0);

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(5.0))
            .pt(px(4.0))
            .child(
                div()
                    .w_full()
                    .h(px(6.0))
                    .rounded(px(99.0))
                    .bg(pal.control_track)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(frac))
                            .rounded(px(99.0))
                            .bg(pal.accent),
                    ),
            )
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        truncated_text_with_tooltip(
                            SharedString::from(format!("ocr-dl-prog-{id_tag}")),
                            left_label,
                            11.8,
                            FontWeight::MEDIUM,
                            pal.text_muted,
                        )
                        .flex_1(),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent_text)
                            .child(ltr_isolate(&right_label)),
                    ),
            )
    }

    /// OCR Tab 3 (`models`): 核心模型 + Server + MI-GAN 修补 + 4 小语种扩展包 + 联动预警 + 380ms 进度条
    pub(super) fn render_ocr_models_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ms = self
            .media_todo.ocr_status
            .get("modelStatus")
            .unwrap_or(&self.media_todo.ocr_status)
            .clone();
        let inpaint = self.media_todo.inpaint_status.clone();

        let ocr_dom = self.domains.get("ocr");
        let engine_cfg = ocr_dom
            .and_then(|v| v.get("engine"))
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string();
        let script_mode_cfg = ocr_dom
            .and_then(|v| v.get("scriptMode"))
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string();

        let mobile_ok = ms.get("installed").and_then(Value::as_bool).unwrap_or(false);
        let server_ok = ms
            .get("serverInstalled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let upgrade_avail = ms
            .get("upgradeAvailable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let any_ocr_dl = ms
            .get("downloading")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dl_server_flag = ms
            .get("downloadingServer")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dl_script_id = ms
            .get("downloadingScriptPack")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        // 严格防串台 3 路互斥判定
        let dl_mobile = any_ocr_dl && !dl_server_flag && dl_script_id.is_empty();
        let dl_server = any_ocr_dl && dl_server_flag;
        let dl_script = any_ocr_dl && !dl_script_id.is_empty();

        let ocr_model_dir = ms
            .get("modelDir")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let pct_ocr = ms
            .get("progressPercent")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let ocr_state = ms.get("state").and_then(Value::as_str).unwrap_or("");
        let ocr_error_msg = ms
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let ocr_is_err = ocr_state.eq_ignore_ascii_case("error");

        let inpaint_ok = inpaint
            .get("installed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dl_inpaint = inpaint
            .get("downloading")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let inpaint_gpu = inpaint
            .get("usingGpu")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let inpaint_dir = inpaint
            .get("modelDir")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let pct_inpaint = inpaint
            .get("progressPercent")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let inpaint_state = inpaint.get("state").and_then(Value::as_str).unwrap_or("");
        let inpaint_error_msg = inpaint
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let inpaint_is_err = inpaint_state.eq_ignore_ascii_case("error");

        let ocr_manifest = ms.get("downloadManifest").unwrap_or(&Value::Null);
        let inpaint_manifest = inpaint.get("downloadManifest").unwrap_or(&Value::Null);
        let fallback_pack = |pid: &str, title: &str, dir: &str, ok: bool| OfflineModelPackSpec {
            pack_id: pid.to_string(),
            pack_title: title.to_string(),
            target_dir: dir.to_string(),
            installed: ok,
            files: Vec::new(),
        };
        let mobile_pack = find_offline_pack_spec(ocr_manifest, "mobile_base")
            .unwrap_or_else(|| fallback_pack("mobile_base", "PP-OCRv6 Mobile", &ocr_model_dir, mobile_ok));
        let server_pack = find_offline_pack_spec(ocr_manifest, "server_enhance")
            .unwrap_or_else(|| fallback_pack("server_enhance", "PP-OCRv6 Server", &ocr_model_dir, server_ok));
        let inpaint_pack = find_offline_pack_spec(inpaint_manifest, "ai_inpaint_migan_512")
            .unwrap_or_else(|| fallback_pack("ai_inpaint_migan_512", "MI-GAN 512 AI Inpaint", &inpaint_dir, inpaint_ok));

        let mobile_err_auto = ocr_is_err && !dl_server_flag && dl_script_id.is_empty();
        let server_err_auto = ocr_is_err
            && (dl_server_flag || (mobile_ok && !server_ok && dl_script_id.is_empty()));
        let script_err_auto = ocr_is_err && !dl_script_id.is_empty();
        let inpaint_err_auto = inpaint_is_err;

        let mobile_manifest_open = self.is_offline_manifest_open("mobile_base", mobile_err_auto);
        let server_manifest_open = self.is_offline_manifest_open("server_enhance", server_err_auto);
        let inpaint_manifest_open =
            self.is_offline_manifest_open("ai_inpaint_migan_512", inpaint_err_auto);
        let script_manifest_open = self.is_offline_manifest_open("script_packs", script_err_auto);
        let active_script_manifest_lang = self
            .ui_strings
            .get("offline_manifest_script_lang")
            .cloned()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                if !dl_script_id.is_empty() && dl_script_id != "all" {
                    Some(dl_script_id.clone())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "korean".to_string());
        let active_script_pack_id = format!("script_{active_script_manifest_lang}");
        let active_script_pack = find_offline_pack_spec(ocr_manifest, &active_script_pack_id)
            .unwrap_or_else(|| {
                fallback_pack(
                    &active_script_pack_id,
                    &active_script_manifest_lang,
                    &ocr_model_dir,
                    false,
                )
            });

        let mobile_drawer = if mobile_manifest_open {
            Some(self.render_offline_pack_drawer(
                "ocr-off-mobile",
                false,
                &mobile_pack,
                is_narrow,
                pal,
                cx,
            ))
        } else {
            None
        };
        let server_drawer = if server_manifest_open {
            Some(self.render_offline_pack_drawer(
                "ocr-off-server",
                false,
                &server_pack,
                is_narrow,
                pal,
                cx,
            ))
        } else {
            None
        };
        let inpaint_drawer = if inpaint_manifest_open {
            Some(self.render_offline_pack_drawer(
                "ocr-off-inpaint",
                true,
                &inpaint_pack,
                is_narrow,
                pal,
                cx,
            ))
        } else {
            None
        };
        let script_drawer = if script_manifest_open {
            Some(self.render_offline_pack_drawer(
                &format!("ocr-off-script-{active_script_manifest_lang}"),
                false,
                &active_script_pack,
                is_narrow,
                pal,
                cx,
            ))
        } else {
            None
        };
        let safe_cpu_banner = self.render_ocr_safe_cpu_banner("models", &ms, pal, cx);

        // 若切回页面时后端仍在下载，自动拉起 380ms 进度轮询
        if any_ocr_dl {
            self.ensure_ocr_model_poll_running(cx);
        }
        if dl_inpaint {
            self.ensure_inpaint_model_poll_running(cx);
        }

        // 解析 4 个小语种包实时状态
        let mut pack_states: HashMap<String, (bool, bool, u64)> = HashMap::new();
        for meta in OCR_SCRIPT_PACK_CATALOG {
            pack_states.insert(meta.id.to_string(), (false, false, meta.est_bytes));
        }
        if let Some(arr) = ms.get("scriptPacks").and_then(Value::as_array) {
            for p in arr {
                if let Some(pid) = p.get("id").and_then(Value::as_str) {
                    let inst = p.get("installed").and_then(Value::as_bool).unwrap_or(false);
                    let dl = p
                        .get("downloading")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let bytes = p
                        .get("fileBytes")
                        .and_then(Value::as_u64)
                        .filter(|&b| b > 0)
                        .or_else(|| p.get("estimatedBytes").and_then(Value::as_u64))
                        .unwrap_or(8_000_000);
                    pack_states.insert(pid.to_string(), (inst, dl, bytes));
                }
            }
        }
        let installed_pack_cnt = OCR_SCRIPT_PACK_CATALOG
            .iter()
            .filter(|m| pack_states.get(m.id).map(|v| v.0).unwrap_or(false))
            .count();
        let missing_pack_bytes: u64 = OCR_SCRIPT_PACK_CATALOG
            .iter()
            .filter(|m| !pack_states.get(m.id).map(|v| v.0).unwrap_or(false))
            .map(|m| pack_states.get(m.id).map(|v| v.2).unwrap_or(m.est_bytes))
            .sum();

        // 联动预警判定：强制离线 PP-OCRv6 但未下载基础模型，或所选小语种路由尚未安装
        let offline_core_missing =
            matches!(engine_cfg.as_str(), "paddle" | "ppocr_v4" | "ppocr") && !mobile_ok;
        let missing_script_pack =
            if !script_mode_cfg.is_empty() && !script_mode_cfg.eq_ignore_ascii_case("auto") {
                OCR_SCRIPT_PACK_CATALOG.iter().find(|m| {
                    m.id.eq_ignore_ascii_case(&script_mode_cfg)
                        && !pack_states.get(m.id).map(|v| v.0).unwrap_or(false)
                })
            } else {
                None
            };
        let dl_script_label = OCR_SCRIPT_PACK_CATALOG
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(&dl_script_id))
            .map(|m| i18n::tr_zh_str(m.name))
            .unwrap_or_else(|| i18n::tr_zh_str("小语种扩展包"));

        v_flex()
            .gap(px(14.0))
            // ── #250 OCR GPU 自愈状态卡（安全 CPU 模式提示 + 一键恢复 GPU） ──
            .when_some(safe_cpu_banner, |col, banner| col.child(banner))
            // ── 联动高亮预警 1：已选离线 PP-OCRv6 但基础模型未下载 ────────
            .when(offline_core_missing, |col| {
                col.child(
                    notice_banner(
                        "circle-alert",
                        pal.warning,
                        i18n::tr_zh_str("已选择离线 PP-OCRv6 引擎，但基础模型尚未下载"),
                        i18n::tr_zh_str("请先下载约 30 MB 离线基础模型（Mobile），否则截屏识字将无法使用本地高精度推理。"),
                        pal,
                    )
                    .items_center()
                    .child(
                        std_button(
                            "ocr-warn-dl-mobile",
                            if dl_mobile {
                                i18n::tr_zh_str("正在下载...")
                            } else {
                                i18n::tr_zh_str("立即下载基础模型")
                            },
                            BTN_H_COMPACT,
                        )
                        .primary()
                        .flex_shrink_0()
                        .disabled(any_ocr_dl)
                        .icon(t3k_btn_icon("download"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.call_rpc_media_cb(
                                "ocr.downloadModel",
                                json!({ "tier": "mobile" }),
                                5000,
                                window,
                                cx,
                                |view, resp, _, cx| {
                                    if let Some(m) = resp.get("modelStatus").cloned() {
                                        if let Some(obj) = view.media_todo.ocr_status.as_object_mut() {
                                            obj.insert("modelStatus".into(), m);
                                        }
                                    }
                                    view.toast_text = Some((
                                        i18n::tr_zh_str("已开始下载 PP-OCRv6 轻量基础模型 (~30 MB)"),
                                        false,
                                    ));
                                    view.ensure_ocr_model_poll_running(cx);
                                },
                            );
                        })),
                    ),
                )
            })
            // ── 联动高亮预警 2：已选小语种识别路由但对应语种包尚未安装 ───────
            .when_some(missing_script_pack, |col, meta| {
                let pack_id = meta.id;
                let pack_name = i18n::tr_zh_str(meta.name);
                let pack_name_dl = pack_name.clone();
                col.child(
                    notice_banner(
                        "circle-alert",
                        pal.warning,
                        i18n::tr_zh_fmt_str("当前已选择「{{pack_name}}」路由，但该语种包尚未安装", &[("pack_name", &pack_name)]),
                        i18n::tr_zh_str("点击右侧一键安装即可解锁对应小语种高精度离线识字。"),
                        pal,
                    )
                    .items_center()
                    .flex_wrap()
                    .child(
                        std_button(
                            "ocr-warn-dl-script",
                            if dl_script { i18n::tr_zh_str("正在下载...") } else { i18n::tr_zh_str("立即一键安装") },
                            BTN_H_COMPACT,
                        )
                        .primary()
                        .flex_shrink_0()
                        .disabled(any_ocr_dl)
                        .icon(t3k_btn_icon("download"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let pack_name_cb = pack_name_dl.clone();
                            this.call_rpc_media_cb(
                                "ocr.downloadScriptPack",
                                json!({ "packId": pack_id }),
                                5000,
                                window,
                                cx,
                                move |view, resp, _, cx| {
                                    if let Some(m) = resp.get("modelStatus").cloned() {
                                        if let Some(obj) = view.media_todo.ocr_status.as_object_mut() {
                                            obj.insert("modelStatus".into(), m);
                                        }
                                    }
                                    view.toast_text = Some((
                                        i18n::tr_zh_fmt_str("已启动 {{pack_name}} 后台下载", &[("pack_name", &pack_name_cb)]),
                                        false,
                                    ));
                                    view.ensure_ocr_model_poll_running(cx);
                                },
                            );
                        })),
                    ),
                )
            })
            // ── 卡片 1：核心与增强离线 AI 模型 ──────────────────────────────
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
                            .child(section_heading(i18n::tr_zh_str("离线 AI 模型仓库（全本地推理，零数据上传）"), pal).text_start_dir())
                            .when(!ocr_model_dir.is_empty(), |r| {
                                let dir_open = ocr_model_dir.clone();
                                let dir_tip = fmt_bilingual(
                                    "打开离线模型目录：{{dir}}",
                                    "Open offline models folder: {{dir}}",
                                    &[("dir", ocr_model_dir.as_str())],
                                );
                                r.child(
                                    std_button("ocr-open-model-dir", i18n::tr_zh_str("打开模型目录"), BTN_H_COMPACT)
                                        .outline()
                                        .px(crate::typography::spx(10.0))
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("folder-open"))
                                        .tooltip(dir_tip)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action(
                                                "system.openFolder",
                                                json!({ "path": dir_open }),
                                                i18n::tr_zh_str("已打开离线模型存储目录"),
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    )
                    .when(!ocr_model_dir.is_empty(), |col| {
                        col.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(2.0))
                                .gap(px(5.0))
                                .items_center()
                                .child(lucide_svg("folder", 12.5).flex_shrink_0().text_color(pal.text_muted))
                                .child(
                                    div()
                                        .max_w(px(520.0))
                                        .min_w_0()
                                        .child(truncated_text_with_tooltip(
                                            "ocr-model-dir-path",
                                            i18n::tr_zh_fmt_str("本地存储目录：{{ocr_model_dir}}", &[("ocr_model_dir", &format!("{}", ocr_model_dir))]),
                                            11.8,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )),
                                ),
                        )
                    })
                    .child(
                        elevated_card(pal)
                            .overflow_hidden()
                            // 1. PP-OCRv6 Mobile (~30 MB)
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(16.0))
                                    .py(px(13.0))
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(3.0))
                                                    .child(
                                                        h_dir()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .child(i18n::tr_zh_str("DeepOCR PP-OCRv6 轻量主力模型 (Mobile)")),
                                                            )
                                                            .child(if dl_mobile {
                                                                pulsing_status_pill(
                                                                    "dl-ocr-mobile",
                                                                    pal.accent,
                                                                    i18n::tr_zh_fmt_str("下载中 {{pct_ocr}}%", &[("pct_ocr", &format!("{}", pct_ocr))]),
                                                                    pal,
                                                                )
                                                            } else if mobile_ok && upgrade_avail {
                                                                status_pill(
                                                                    pal.accent,
                                                                    i18n::tr_zh_str("可升级至 v6"),
                                                                    pal,
                                                                )
                                                            } else if mobile_ok {
                                                                status_pill(pal.success, i18n::tr_zh_str("已就绪"), pal)
                                                            } else {
                                                                status_pill(pal.text_muted, i18n::tr_zh_str("未下载"), pal)
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("体积约 30 MB · 内置 50 种语言（中英日及拉丁语系），毫秒级高精度离线识字")),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(6.0))
                                                    .when(dl_mobile, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-cancel-mobile",
                                                                i18n::tr_zh_str("取消下载"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "ocr.cancelModelDownload",
                                                                    json!({}),
                                                                    i18n::tr_zh_str("已取消 PP-OCRv6 模型下载"),
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .when(!dl_mobile && (!mobile_ok || upgrade_avail), |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-dl-mobile",
                                                                if upgrade_avail {
                                                                    i18n::tr_zh_str("一键升级至 PP-OCRv6")
                                                                } else {
                                                                    i18n::tr_zh_str("下载模型 (~30 MB)")
                                                                },
                                                                BTN_H_COMPACT,
                                                            )
                                                            .primary()
                                                            .flex_shrink_0()
                                                            .disabled(any_ocr_dl)
                                                            .icon(t3k_btn_icon("download"))
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.call_rpc_media_cb(
                                                                        "ocr.downloadModel",
                                                                        json!({ "tier": "mobile" }),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        |view, resp, _, cx| {
                                                                            if let Some(m) = resp
                                                                                .get("modelStatus")
                                                                                .cloned()
                                                                            {
                                                                                if let Some(obj) = view
                                                                                    .media_todo.ocr_status
                                                                                    .as_object_mut()
                                                                                {
                                                                                    obj.insert(
                                                                                        "modelStatus"
                                                                                            .into(),
                                                                                        m,
                                                                                    );
                                                                                }
                                                                            }
                                                                            view.toast_text = Some((
                                                                                i18n::tr_zh_str("已开始下载 PP-OCRv6 轻量模型 (~30 MB)"),
                                                                                false,
                                                                            ));
                                                                            view.ensure_ocr_model_poll_running(cx);
                                                                        },
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .child(
                                                        std_button(
                                                            "ocr-mobile-offline-toggle",
                                                            if mobile_manifest_open {
                                                                i18n::tr_zh_str("收起离线直链")
                                                            } else {
                                                                i18n::tr_zh_str("离线下载链接 / 本地导入")
                                                            },
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .flex_shrink_0()
                                                        .icon(t3k_btn_icon(if mobile_manifest_open {
                                                            "chevron-up"
                                                        } else {
                                                            "link"
                                                        }))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.toggle_offline_manifest_open(
                                                                "mobile_base",
                                                                mobile_manifest_open,
                                                                cx,
                                                            );
                                                        })),
                                                    ),
                                            ),
                                    )
                                    .when(mobile_err_auto && !ocr_error_msg.is_empty(), |col| {
                                        col.child(notice_banner(
                                            "circle-alert",
                                            pal.danger,
                                            i18n::tr_zh_str("在线下载未完成，已自动展开离线直链与本地导入"),
                                            friendly_backend_error(&ocr_error_msg),
                                            pal,
                                        ))
                                    })
                                    .when(dl_mobile, |col| {
                                        col.child(self.render_model_download_progress(
                                            "mobile",
                                            &ms,
                                            "PP-OCRv6 Mobile",
                                            pal,
                                        ))
                                    })
                                    .when_some(mobile_drawer, |col, drawer| col.child(drawer)),
                            )
                            // 2. PP-OCRv6 Server (~73 MB)
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(16.0))
                                    .py(px(13.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(3.0))
                                                    .child(
                                                        h_dir()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .child(i18n::tr_zh_str("DeepOCR PP-OCRv6 服务端精修模型 (Server)")),
                                                            )
                                                            .child(if dl_server {
                                                                pulsing_status_pill(
                                                                    "dl-ocr-server",
                                                                    pal.accent,
                                                                    i18n::tr_zh_fmt_str("下载中 {{pct_ocr}}%", &[("pct_ocr", &format!("{}", pct_ocr))]),
                                                                    pal,
                                                                )
                                                            } else if server_ok {
                                                                status_pill(pal.success, i18n::tr_zh_str("已就绪"), pal)
                                                            } else {
                                                                status_pill(pal.text_muted, i18n::tr_zh_str("未下载"), pal)
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("体积约 73 MB · 面向复杂多栏排版、密集表格与低清截图的高精度增强包")),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(6.0))
                                                    .when(dl_server, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-cancel-server",
                                                                i18n::tr_zh_str("取消下载"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "ocr.cancelModelDownload",
                                                                    json!({}),
                                                                    i18n::tr_zh_str("已取消 Server 精修模型下载"),
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .when(!dl_server && !server_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-dl-server",
                                                                i18n::tr_zh_str("下载精修包 (~73 MB)"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .disabled(any_ocr_dl)
                                                            .icon(t3k_btn_icon("download"))
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.call_rpc_media_cb(
                                                                        "ocr.downloadModel",
                                                                        json!({ "tier": "server" }),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        |view, resp, _, cx| {
                                                                            if let Some(m) = resp
                                                                                .get("modelStatus")
                                                                                .cloned()
                                                                            {
                                                                                if let Some(obj) = view
                                                                                    .media_todo.ocr_status
                                                                                    .as_object_mut()
                                                                                {
                                                                                    obj.insert(
                                                                                        "modelStatus"
                                                                                            .into(),
                                                                                        m,
                                                                                    );
                                                                                }
                                                                            }
                                                                            view.toast_text = Some((
                                                                                i18n::tr_zh_str("已开始下载 PP-OCRv6 Server 精修模型 (~73 MB)"),
                                                                                false,
                                                                            ));
                                                                            view.ensure_ocr_model_poll_running(cx);
                                                                        },
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .when(!dl_server && server_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-del-server",
                                                                i18n::tr_zh_str("卸载"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .disabled(any_ocr_dl)
                                                            .icon(t3k_btn_icon("trash-2"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "ocr.deleteServerModel",
                                                                    json!({}),
                                                                    i18n::tr_zh_str("已卸载 PP-OCRv6 Server 精修模型"),
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .child(
                                                        std_button(
                                                            "ocr-server-offline-toggle",
                                                            if server_manifest_open {
                                                                i18n::tr_zh_str("收起离线直链")
                                                            } else {
                                                                i18n::tr_zh_str("离线下载链接 / 本地导入")
                                                            },
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .flex_shrink_0()
                                                        .icon(t3k_btn_icon(if server_manifest_open {
                                                            "chevron-up"
                                                        } else {
                                                            "link"
                                                        }))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.toggle_offline_manifest_open(
                                                                "server_enhance",
                                                                server_manifest_open,
                                                                cx,
                                                            );
                                                        })),
                                                    ),
                                            ),
                                    )
                                    .when(server_err_auto && !ocr_error_msg.is_empty(), |col| {
                                        col.child(notice_banner(
                                            "circle-alert",
                                            pal.danger,
                                            i18n::tr_zh_str("Server 精修模型在线下载未完成，已自动展开离线直链与本地导入"),
                                            friendly_backend_error(&ocr_error_msg),
                                            pal,
                                        ))
                                    })
                                    .when(dl_server, |col| {
                                        col.child(self.render_model_download_progress(
                                            "server",
                                            &ms,
                                            "PP-OCRv6 Server",
                                            pal,
                                        ))
                                    })
                                    .when_some(server_drawer, |col, drawer| col.child(drawer)),
                            )
                            // 3. AI 局部修补模型 (MI-GAN v2 · ~27 MB)
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(16.0))
                                    .py(px(13.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(3.0))
                                                    .child(
                                                        h_dir()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .child(i18n::tr_zh_str("AI 局部背景修补模型 (MI-GAN v2)")),
                                                            )
                                                            .child(if dl_inpaint {
                                                                pulsing_status_pill(
                                                                    "dl-ocr-inpaint",
                                                                    pal.accent,
                                                                    i18n::tr_zh_fmt_str("下载中 {{pct_inpaint}}%", &[("pct_inpaint", &format!("{}", pct_inpaint))]),
                                                                    pal,
                                                                )
                                                            } else if inpaint_ok {
                                                                status_pill(
                                                                    pal.success,
                                                                    if inpaint_gpu {
                                                                        i18n::tr_zh_str("已就绪 · GPU 加速")
                                                                    } else {
                                                                        i18n::tr_zh_str("已就绪 · CPU 推理")
                                                                    },
                                                                    pal,
                                                                )
                                                            } else {
                                                                status_pill(pal.text_muted, i18n::tr_zh_str("未下载"), pal)
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("体积约 27 MB · 用于复杂照片/海报背景的原位译图与贴图改字无痕背景补全")),
                                                    )
                                                    .when(!inpaint_dir.is_empty() && inpaint_ok, |c| {
                                                        c.child(
                                                            truncated_text_with_tooltip(
                                                                "ocr-inpaint-dir-path",
                                                                i18n::tr_zh_fmt_str("存储路径：{{inpaint_dir}}", &[("inpaint_dir", &format!("{}", inpaint_dir))]),
                                                                11.8,
                                                                FontWeight::MEDIUM,
                                                                pal.text_muted,
                                                            )
                                                            .w_full(),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(6.0))
                                                    .when(!inpaint_dir.is_empty() && inpaint_ok, |r| {
                                                        let idir = inpaint_dir.clone();
                                                        r.child(
                                                            icon_button(
                                                                "ocr-inpaint-dir",
                                                                "folder-open",
                                                                i18n::tr_zh_str("打开修补模型目录"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.invoke_host_action(
                                                                        "system.openFolder",
                                                                        json!({ "path": idir }),
                                                                        i18n::tr_zh_str("已打开 AI 修补模型目录"),
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .when(dl_inpaint, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-cancel-inpaint",
                                                                i18n::tr_zh_str("取消下载"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "capture.cancelInpaintModelDownload",
                                                                    json!({}),
                                                                    i18n::tr_zh_str("已取消 AI 修补模型下载"),
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .when(!dl_inpaint && !inpaint_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-dl-inpaint",
                                                                i18n::tr_zh_str("下载模型 (~27 MB)"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .icon(t3k_btn_icon("download"))
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.call_rpc_media_cb(
                                                                        "capture.downloadInpaintModel",
                                                                        json!({}),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        |view, resp, _, cx| {
                                                                            if let Some(m) = resp
                                                                                .get("modelStatus")
                                                                                .cloned()
                                                                            {
                                                                                view.media_todo.inpaint_status = m;
                                                                            }
                                                                            view.toast_text = Some((
                                                                                i18n::tr_zh_str("已开始下载 AI 局部修补模型 (~27 MB)"),
                                                                                false,
                                                                            ));
                                                                            view.ensure_inpaint_model_poll_running(cx);
                                                                        },
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .when(!dl_inpaint && inpaint_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-del-inpaint",
                                                                i18n::tr_zh_str("卸载"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .icon(t3k_btn_icon("trash-2"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "capture.deleteInpaintModel",
                                                                    json!({}),
                                                                    i18n::tr_zh_str("已卸载 AI 局部修补模型"),
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .child(
                                                        std_button(
                                                            "ocr-inpaint-offline-toggle",
                                                            if inpaint_manifest_open {
                                                                i18n::tr_zh_str("收起离线直链")
                                                            } else {
                                                                i18n::tr_zh_str("离线下载链接 / 本地导入")
                                                            },
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .flex_shrink_0()
                                                        .icon(t3k_btn_icon(if inpaint_manifest_open {
                                                            "chevron-up"
                                                        } else {
                                                            "link"
                                                        }))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.toggle_offline_manifest_open(
                                                                "ai_inpaint_migan_512",
                                                                inpaint_manifest_open,
                                                                cx,
                                                            );
                                                        })),
                                                    ),
                                            ),
                                    )
                                    .when(inpaint_err_auto && !inpaint_error_msg.is_empty(), |col| {
                                        col.child(notice_banner(
                                            "circle-alert",
                                            pal.danger,
                                            i18n::tr_zh_str("AI 修补模型在线下载未完成，已自动展开离线直链与本地导入"),
                                            friendly_backend_error(&inpaint_error_msg),
                                            pal,
                                        ))
                                    })
                                    .when(dl_inpaint, |col| {
                                        col.child(self.render_model_download_progress(
                                            "inpaint",
                                            &inpaint,
                                            &i18n::tr_zh_str("AI 局部修补模型 (MI-GAN v2)"),
                                            pal,
                                        ))
                                    })
                                    .when_some(inpaint_drawer, |col, drawer| col.child(drawer))
                                    .child(
                                        h_dir()
                                            .px(px(10.0))
                                            .py(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(lucide_svg("shield", 13.0).text_color(pal.text_muted))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("合规声明：仅限正当文档排版、截图翻译与演示隐私脱敏用途，严禁用于伪造账单/聊天记录/公文或非法去除版权水印。")),
                                            ),
                                    ),
                            ),
                    ),
            )
            // ── 卡片 2：额外小语种识别包（韩 / 俄 / 阿 / 泰） ──────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.5))
                                    .child(
                                        h_dir()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("globe", 15.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_str("额外小语种识别包（韩 / 俄 / 阿 / 泰）")),
                                            )
                                            .child(if dl_script {
                                                pulsing_status_pill(
                                                    "dl-ocr-script",
                                                    pal.accent,
                                                    i18n::tr_zh_fmt_str("下载中 {{pct_ocr}}%", &[("pct_ocr", &format!("{}", pct_ocr))]),
                                                    pal,
                                                )
                                            } else {
                                                status_pill(
                                                    if installed_pack_cnt == 4 {
                                                        pal.success
                                                    } else if installed_pack_cnt > 0 {
                                                        pal.accent
                                                    } else {
                                                        pal.text_muted
                                                    },
                                                    i18n::tr_zh_fmt_str("已装 {{installed_pack_cnt}}/4 包", &[("installed_pack_cnt", &format!("{}", installed_pack_cnt))]),
                                                    pal,
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("默认核心包已覆盖中英日与常见欧文；按需单选安装下列扩展包即可解锁小语种离线高精度识别")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(if dl_script {
                                        std_button("ocr-cancel-script", i18n::tr_zh_str("取消下载"), BTN_H_COMPACT)
                                            .outline()
                                            .flex_shrink_0()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "ocr.cancelModelDownload",
                                                    json!({}),
                                                    i18n::tr_zh_str("已取消小语种包下载"),
                                                    "ocr",
                                                    cx,
                                                );
                                            }))
                                            .into_any_element()
                                    } else if installed_pack_cnt < OCR_SCRIPT_PACK_CATALOG.len() {
                                        std_button(
                                            "ocr-dl-all-scripts",
                                            i18n::tr_zh_fmt_str("一键下载全部缺失包 ({{size}})", &[("size", &format!("{}", format_pack_mb(missing_pack_bytes)))]),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .disabled(any_ocr_dl)
                                        .icon(t3k_btn_icon("download"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "ocr.downloadScriptPack",
                                                json!({ "packId": "all" }),
                                                5000,
                                                window,
                                                cx,
                                                |view, resp, _, cx| {
                                                    if let Some(m) = resp.get("modelStatus").cloned() {
                                                        if let Some(obj) = view.media_todo.ocr_status.as_object_mut() {
                                                            obj.insert("modelStatus".into(), m);
                                                        }
                                                    }
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_str("已启动全部缺失小语种包后台下载"),
                                                        false,
                                                    ));
                                                    view.ensure_ocr_model_poll_running(cx);
                                                },
                                            );
                                        }))
                                        .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    })
                                    .child(
                                        std_button(
                                            "ocr-scripts-offline-toggle",
                                            if script_manifest_open {
                                                i18n::tr_zh_str("收起离线直链")
                                            } else {
                                                i18n::tr_zh_str("离线下载链接 / 本地导入")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon(if script_manifest_open {
                                            "chevron-up"
                                        } else {
                                            "link"
                                        }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_offline_manifest_open(
                                                "script_packs",
                                                script_manifest_open,
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    .when(script_err_auto && !ocr_error_msg.is_empty(), |col| {
                        col.child(notice_banner(
                            "circle-alert",
                            pal.danger,
                            i18n::tr_zh_str("小语种扩展包在线下载未完成，已自动展开离线直链与本地导入"),
                            friendly_backend_error(&ocr_error_msg),
                            pal,
                        ))
                    })
                    .when(dl_script, |col| {
                        col.child(self.render_model_download_progress(
                            "script",
                            &ms,
                            &dl_script_label,
                            pal,
                        ))
                    })
                    // 4 张独立语言包卡片（2×2 网格 / 窄屏单列）
                    .child(
                        v_flex().gap(px(9.0)).children(
                            OCR_SCRIPT_PACK_CATALOG
                                .chunks(if is_narrow { 1 } else { 2 })
                                .map(|pair| {
                                    h_dir().w_full().gap(px(9.0)).children(pair.iter().map(
                                        |meta| {
                                            let (inst, pack_dl, bytes) = pack_states
                                                .get(meta.id)
                                                .copied()
                                                .unwrap_or((false, false, meta.est_bytes));
                                            let this_dl = dl_script
                                                && (pack_dl
                                                    || dl_script_id.eq_ignore_ascii_case(meta.id));
                                            let pid = meta.id;
                                            let pname = i18n::tr_zh_str(meta.name);
                                            let pname_del = pname.clone();
                                            let pname_dl = pname.clone();
                                            h_dir()
                                                .flex_1()
                                                .min_w_0()
                                                .p(px(12.0))
                                                .rounded(px(R_CARD))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(if inst {
                                                    pal.accent_border
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .items_center()
                                                .justify_between()
                                                .flex_wrap()
                                                .gap(px(10.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(180.0))
                                                        .items_start_dir()
                                                        .gap(px(3.0))
                                                        .child(
                                                            h_dir()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .flex_wrap()
                                                                .child(
                                                                    div()
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .child(pname),
                                                                )
                                                                .child(inline_code_pill(
                                                                    format_pack_mb(bytes),
                                                                    pal,
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh(meta.desc)),
                                                        ),
                                                )
                                                .child(
                                                    h_dir()
                                                        .flex_shrink_0()
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .child(
                                                            icon_button(
                                                                SharedString::from(format!("sp-off-{pid}")),
                                                                "link",
                                                                i18n::tr_zh_str("查看离线下载直链 / 本地导入"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let was_same = this
                                                                    .ui_strings
                                                                    .get("offline_manifest_script_lang")
                                                                    .map(|s| s == pid)
                                                                    .unwrap_or(false);
                                                                if script_manifest_open && was_same {
                                                                    this.ui_strings.insert(
                                                                        "offline_manifest_open:script_packs".into(),
                                                                        "closed".into(),
                                                                    );
                                                                } else {
                                                                    this.ui_strings.insert(
                                                                        "offline_manifest_script_lang".into(),
                                                                        pid.to_string(),
                                                                    );
                                                                    this.ui_strings.insert(
                                                                        "offline_manifest_open:script_packs".into(),
                                                                        "open".into(),
                                                                    );
                                                                }
                                                                cx.notify();
                                                            })),
                                                        )
                                                        .child(if this_dl {
                                                            pulsing_status_pill(
                                                                SharedString::from(format!("sp-dl-{pid}")),
                                                                pal.accent,
                                                                format!("{pct_ocr}%"),
                                                                pal,
                                                            )
                                                            .flex_shrink_0()
                                                            .into_any_element()
                                                        } else if inst {
                                                            h_dir()
                                                                .flex_shrink_0()
                                                                .gap(px(5.0))
                                                                .items_center()
                                                                .child(status_pill(
                                                                    pal.success,
                                                                    i18n::tr_zh_str("已安装"),
                                                                    pal,
                                                                ))
                                                                .child(
                                                                    icon_button(
                                                                        SharedString::from(format!(
                                                                            "sp-del-{pid}"
                                                                        )),
                                                                        "trash-2",
                                                                        i18n::tr_zh_str("卸载此小语种包"),
                                                                        BTN_H_COMPACT,
                                                                    )
                                                                    .flex_shrink_0()
                                                                    .disabled(any_ocr_dl)
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.invoke_host_action_and_refresh(
                                                                                "ocr.deleteScriptPack",
                                                                                json!({ "packId": pid }),
                                                                                i18n::tr_zh_fmt_str(
                                                                                    "已卸载 {{name}}",
                                                                                    &[("name", &pname_del)],
                                                                                ),
                                                                                "ocr",
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                                .into_any_element()
                                                        } else {
                                                            std_button(
                                                                SharedString::from(format!("sp-ins-{pid}")),
                                                                i18n::tr_zh_str("安装"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .disabled(any_ocr_dl)
                                                            .icon(t3k_btn_icon("download"))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let pname_cb = pname_dl.clone();
                                                                    this.call_rpc_media_cb(
                                                                        "ocr.downloadScriptPack",
                                                                        json!({ "packId": pid }),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        move |view, resp, _, cx| {
                                                                            if let Some(m) = resp
                                                                                .get("modelStatus")
                                                                                .cloned()
                                                                            {
                                                                                if let Some(obj) = view
                                                                                    .media_todo.ocr_status
                                                                                    .as_object_mut()
                                                                                {
                                                                                    obj.insert(
                                                                                        "modelStatus"
                                                                                            .into(),
                                                                                        m,
                                                                                    );
                                                                                }
                                                                            }
                                                                            view.toast_text = Some((
                                                                                i18n::tr_zh_fmt_str(
                                                                                    "已启动 {{name}} 后台下载",
                                                                                    &[("name", &pname_cb)],
                                                                                ),
                                                                                false,
                                                                            ));
                                                                            view.ensure_ocr_model_poll_running(cx);
                                                                        },
                                                                    );
                                                                },
                                                            ))
                                                            .into_any_element()
                                                        }),
                                                )
                                        },
                                    ))
                                }),
                        ),
                    )
                    .when_some(script_drawer, |col, drawer| {
                        let cur_lang = active_script_manifest_lang.clone();
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_str("选择要查看离线直链的小语种包：")),
                                        )
                                        .child(segmented_track(pal).flex_wrap().children(
                                            OCR_SCRIPT_PACK_CATALOG.iter().map(|meta| {
                                                let pid = meta.id;
                                                segmented_item(
                                                    SharedString::from(format!("sp-off-tab-{pid}")),
                                                    i18n::tr_zh_str(meta.name),
                                                    cur_lang == pid,
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert(
                                                        "offline_manifest_script_lang".into(),
                                                        pid.to_string(),
                                                    );
                                                    cx.notify();
                                                }))
                                            }),
                                        )),
                                )
                                .child(drawer),
                        )
                    }),
            )
    }

}
