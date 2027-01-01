use super::*;

impl TranslatorAppView {
    pub(super) fn refresh_settings_only(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let tx = self.async_tx.clone();
        call_rpc("translator", "translate.getSettings", json!({}), move |val| {
            let _ = tx.send(TranslatorAsyncMsg::SettingsLoaded(val));
        });
        cx.notify();
    }

    pub(super) fn refresh_initial_state(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        self.refresh_settings_only(cx);
        self.refresh_history_and_vocab();
    }

    pub(super) fn refresh_history_and_vocab(&self) {
        if !is_ipc_connected() {
            return;
        }
        let tx_h = self.async_tx.clone();
        call_rpc(
            "translator",
            "translate.getHistory",
            json!({ "limit": 80 }),
            move |val| {
                let _ = tx_h.send(TranslatorAsyncMsg::HistoryLoaded(parse_history_response(&val)));
            },
        );
        let tx_v = self.async_tx.clone();
        call_rpc("translator", "translate.getVocab", json!({}), move |val| {
            let _ = tx_v.send(TranslatorAsyncMsg::VocabLoaded(parse_vocab_response(&val)));
        });
    }

    pub(super) fn show_toast(&mut self, message: String, is_error: bool, cx: &mut Context<Self>) {
        self.toast_seq = self.toast_seq.wrapping_add(1);
        let seq = self.toast_seq;
        self.toast = Some((message, is_error, Instant::now()));
        let dur = Duration::from_millis(if is_error { 4500 } else { 3000 });
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(dur).await;
            let _ = weak.update(cx, |this, cx| {
                if this.toast_seq == seq {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn schedule_debounced_translate(&mut self, cx: &mut Context<Self>) {
        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        let seq = self.debounce_seq;
        if self.source_text_cache.trim().is_empty() {
            self.translate_seq = self.translate_seq.wrapping_add(1);
            self.translating = false;
            self.dict_loading = false;
            self.engine_results.clear();
            self.dict_result = None;
            self.detected_source_lang.clear();
            self.effective_target_lang.clear();
            return;
        }
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(DEBOUNCE_MS))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.debounce_seq == seq {
                    this.trigger_translate_now(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn effective_allowed_engine_ids(&self) -> Vec<String> {
        self.configured_profiles
            .iter()
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub(super) fn resolve_engine_display_name(&self, eid: &str, fallback: &str) -> String {
        if let Some((_, disp)) = self
            .configured_profiles
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(eid))
            && !disp.trim().is_empty() {
                return disp.clone();
            }
        engine_display_name(eid, fallback)
    }

    pub(super) fn dispatch_single_engine_rpc(
        &self,
        req_seq: u64,
        text: &str,
        engine_id: &str,
        record_history: bool,
    ) {
        let tx = self.async_tx.clone();
        let eid = engine_id.to_string();
        let payload = json!({
            "text": text,
            "sourceLang": self.source_lang,
            "targetLang": self.target_lang,
            "engines": [eid.clone()],
            "promptPreset": self.prompt_preset,
            "recordHistory": record_history,
        });
        call_rpc("translator", "translate.multiTranslate", payload, move |resp| {
            let _ = tx.send(TranslatorAsyncMsg::SingleEngineTranslateDone {
                req_seq,
                engine_id: eid,
                resp,
            });
        });
    }

    pub(super) fn retry_single_engine(&mut self, engine_id: &str, cx: &mut Context<Self>) {
        let text = self.source_text_cache.trim().to_string();
        if text.is_empty() || !is_ipc_connected() {
            return;
        }
        let eid = engine_id.to_string();
        self.engine_results
            .retain(|r| !r.provider_id.eq_ignore_ascii_case(&eid));
        if !self.engine_pending.iter().any(|p| p.eq_ignore_ascii_case(&eid)) {
            self.engine_pending.push(eid.clone());
        }
        self.translating = !self.engine_pending.is_empty();
        let req_seq = self.translate_seq;
        self.dispatch_single_engine_rpc(req_seq, &text, &eid, false);
        cx.notify();
    }

    pub(super) fn trigger_translate_now(&mut self, cx: &mut Context<Self>) {
        let text = self.source_text_cache.trim().to_string();
        if text.is_empty() {
            self.translating = false;
            self.dict_loading = false;
            self.engine_pending.clear();
            self.engine_results.clear();
            self.dict_result = None;
            self.detected_source_lang.clear();
            self.effective_target_lang.clear();
            self.pending_auto_translate_after_settings = false;
            cx.notify();
            return;
        }
        // 冷启动首帧若尚未收到 translate.getSettings，等待真实启用的槽位到位再发起请求，绝不误发默认三引擎
        if is_ipc_connected() && !self.settings_loaded {
            self.pending_auto_translate_after_settings = true;
            self.translating = true;
            self.engine_pending.clear();
            self.engine_results.clear();
            cx.notify();
            return;
        }
        self.pending_auto_translate_after_settings = false;
        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        self.translate_seq = self.translate_seq.wrapping_add(1);
        let req_seq = self.translate_seq;
        let allowed = self.effective_allowed_engine_ids();
        let engines = normalize_compare_engines_with_allowed(&self.selected_engines, &allowed);
        self.selected_engines = engines.clone();

        if !is_ipc_connected() {
            let (det, eff, res, dict) = offline_demo_translation(&text, &engines);
            self.detected_source_lang = det;
            self.effective_target_lang = eff;
            self.engine_results = res;
            self.dict_result = dict;
            self.engine_pending.clear();
            self.translating = false;
            self.dict_loading = false;
            cx.notify();
            return;
        }

        self.translating = true;
        self.engine_pending = engines.clone();
        self.engine_results.clear();
        self.effective_target_lang.clear();

        // 世界级逐引擎并发快显：每家引擎独立异步回流，谁先译完谁先上屏，慢/报错引擎绝不拖死快引擎
        for (slot_idx, eid) in engines.iter().enumerate() {
            self.dispatch_single_engine_rpc(req_seq, &text, eid, slot_idx == 0);
        }

        if let Some(word) = extract_single_english_word(&text) {
            self.dict_loading = true;
            let tx_d = self.async_tx.clone();
            call_rpc(
                "translator",
                "translate.lookupWord",
                json!({ "word": word }),
                move |resp| {
                    let _ = tx_d.send(TranslatorAsyncMsg::LookupWordDone { req_seq, resp });
                },
            );
        } else {
            self.dict_loading = false;
            self.dict_result = None;
        }
        cx.notify();
    }

    pub(super) fn drain_async_messages(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        while let Ok(msg) = self.async_rx.try_recv() {
            changed = true;
            match msg {
                TranslatorAsyncMsg::SettingsLoaded(raw) => {
                    let val = raw.get("settings").filter(|s| s.is_object()).unwrap_or(&raw);
                    let was_loaded = self.settings_loaded;
                    let prev_cfg_target = canonical_lang_key(&self.configured_target_lang);
                    let prev_secondary = canonical_lang_key(&self.secondary_target_lang);
                    let mut lang_pref_changed = false;
                    if let Some(t) = val.get("targetLang").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                        let norm = resolve_workbench_target_lang(t, &i18n::locale_code());
                        if !was_loaded || norm != prev_cfg_target {
                            self.target_lang = norm.clone();
                            lang_pref_changed = was_loaded && norm != prev_cfg_target;
                        }
                        self.configured_target_lang = norm;
                    }
                    if let Some(s) = val.get("secondaryTargetLang").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                        let norm = canonical_lang_key(s);
                        if was_loaded && norm != prev_secondary {
                            lang_pref_changed = true;
                        }
                        self.secondary_target_lang = norm;
                    }
                    if let Some(p) = val
                        .get("promptPreset")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        self.prompt_preset = p.to_string();
                    }
                    if val.get("profiles").and_then(Value::as_array).is_some() {
                        self.configured_profiles = parse_enabled_profiles(val);
                    }
                    let allowed = self.effective_allowed_engine_ids();
                    if let Some(arr) = val.get("compareEngines").and_then(Value::as_array) {
                        let list: Vec<String> = arr.iter().filter_map(Value::as_str).map(String::from).collect();
                        self.selected_engines = normalize_compare_engines_with_allowed(&list, &allowed);
                    } else if !allowed.is_empty() {
                        self.selected_engines = normalize_compare_engines_with_allowed(&self.selected_engines, &allowed);
                    }
                    self.settings_loaded = true;
                    if !self.source_text_cache.trim().is_empty()
                        && (self.pending_auto_translate_after_settings
                            || (lang_pref_changed && canonical_lang_key(&self.source_lang) == "auto"))
                    {
                        self.trigger_translate_now(cx);
                    }
                }
                TranslatorAsyncMsg::SingleEngineTranslateDone {
                    req_seq,
                    engine_id,
                    resp,
                } => {
                    if req_seq != self.translate_seq {
                        continue;
                    }
                    self.engine_pending
                        .retain(|eid| !eid.eq_ignore_ascii_case(&engine_id));
                    self.translating = !self.engine_pending.is_empty();
                    let (_ok, detected, effective, results) =
                        parse_multi_translate_response(&resp);
                    if !detected.is_empty() {
                        self.detected_source_lang = detected;
                    }
                    if !effective.is_empty() {
                        self.effective_target_lang = effective;
                    }
                    let fallback_name = results
                        .first()
                        .map(|r| r.display_name.as_str())
                        .unwrap_or(&engine_id);
                    let resolved_name =
                        self.resolve_engine_display_name(&engine_id, fallback_name);
                    let got_success = merge_single_engine_result(
                        &mut self.engine_results,
                        &self.selected_engines,
                        &engine_id,
                        resolved_name,
                        &resp,
                        results,
                    );
                    if got_success {
                        self.refresh_history_and_vocab();
                    }
                }
                TranslatorAsyncMsg::LookupWordDone { req_seq, resp } => {
                    if req_seq != self.translate_seq {
                        continue;
                    }
                    self.dict_loading = false;
                    self.dict_result = parse_lookup_word_response(&resp);
                }
                TranslatorAsyncMsg::HistoryLoaded(items) => {
                    self.history_items = items;
                }
                TranslatorAsyncMsg::VocabLoaded(items) => {
                    self.vocab_items = items;
                }
                TranslatorAsyncMsg::VocabToggled { word, saved, count } => {
                    let msg = if saved {
                        let base = i18n::t_or_str(
                            "",
                            "已加入生词本（共",
                            "Added to vocab book (total",
                        );
                        let tail = i18n::t_or_str("", "词）", "words)");
                        format!("{base} {count} {tail}: {word}")
                    } else {
                        let base = i18n::t_or_str("", "已移出生词本", "Removed from vocab book");
                        format!("{base}: {word}")
                    };
                    self.show_toast(msg, false, cx);
                    self.refresh_history_and_vocab();
                }
                TranslatorAsyncMsg::VocabExported {
                    success,
                    cancelled,
                    path,
                    count,
                    error,
                } => {
                    if cancelled {
                        continue;
                    }
                    if success {
                        let msg = i18n::tr_zh_fmt_str(
                            "已导出 {{count}} 条生词至：{{path}}",
                            &[("count", &count.to_string()), ("path", path.as_str())],
                        );
                        self.show_toast(msg, false, cx);
                    } else {
                        let err = if error.trim().is_empty() {
                            i18n::t_or_str("", "导出生词本失败", "Failed to export vocab book")
                        } else {
                            friendly_backend_error(&error)
                        };
                        self.show_toast(err, true, cx);
                    }
                }
                TranslatorAsyncMsg::HistoryCleared(ok) => {
                    if ok {
                        self.history_items.clear();
                        self.show_toast(
                            i18n::t_or_str("", "已清空翻译历史", "Translation history cleared"),
                            false,
                            cx,
                        );
                    }
                }
                TranslatorAsyncMsg::ZhConvertDone(resp) => {
                    let outcome = crate::views::translator_zh_convert::parse_zh_convert_response(&resp);
                    let (toast, is_err) = crate::views::translator_zh_convert::format_zh_convert_toast(&outcome);
                    if outcome.success && outcome.changed && !outcome.text.is_empty() {
                        self.engine_results.retain(|r| r.provider_id != "opencc");
                        self.engine_results.insert(0, EngineTranslationItem {
                            provider_id: "opencc".to_string(),
                            display_name: crate::views::translator_zh_convert::format_zh_convert_card_title(&outcome),
                            success: true, text: outcome.text, elapsed_ms: 0, error: String::new(),
                        });
                    }
                    self.show_toast(toast, is_err, cx);
                }
            }
        }
        changed
    }

    pub(super) fn swap_languages(&mut self, cx: &mut Context<Self>) {
        if canonical_lang_key(&self.source_lang) == "auto" {
            let detected = canonical_lang_key(&self.detected_source_lang);
            let cur_tgt = canonical_lang_key(&self.target_lang);
            let next_target = if detected != "auto"
                && detected != cur_tgt
                && SOURCE_LANG_OPTIONS.iter().any(|l| l.code == detected && l.code != "auto")
            {
                detected
            } else if cur_tgt == "zh-Hans" {
                canonical_lang_key(&self.secondary_target_lang)
            } else {
                "zh-Hans".to_string()
            };
            self.source_lang = cur_tgt;
            self.target_lang = next_target;
        } else {
            std::mem::swap(&mut self.source_lang, &mut self.target_lang);
        }
        self.effective_target_lang.clear();
        self.lang_dropdown = None;
        if !self.source_text_cache.trim().is_empty() {
            self.trigger_translate_now(cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn toggle_engine_chip(&mut self, engine_id: &str, cx: &mut Context<Self>) {
        let allowed: Vec<String> = self
            .configured_profiles
            .iter()
            .map(|(id, _)| id.clone())
            .collect();
        match toggle_compare_engine_with_allowed(&self.selected_engines, engine_id, &allowed) {
            Ok(next) => {
                self.selected_engines = next.clone();
                if is_ipc_connected() {
                    call_rpc(
                        "translator",
                        "translate.updateSettings",
                        json!({ "compareEngines": next }),
                        |_| {},
                    );
                }
                if !self.source_text_cache.trim().is_empty() {
                    self.trigger_translate_now(cx);
                } else {
                    cx.notify();
                }
            }
            Err(EngineToggleGuard::MinOneRequired) => {
                self.show_toast(
                    i18n::t_or_str(
                        "",
                        "至少保留 1 个翻译引擎处于启用状态",
                        "Keep at least 1 translation engine enabled",
                    ),
                    true,
                    cx,
                );
            }
            Err(EngineToggleGuard::MaxFourReached) => {
                self.show_toast(
                    i18n::t_or_str(
                        "",
                        "最多同时并行对照 4 家翻译引擎",
                        "Select at most 4 engines for parallel comparison",
                    ),
                    true,
                    cx,
                );
            }
            Err(EngineToggleGuard::UnknownEngine) => {}
        }
    }

    pub(super) fn toggle_topmost(&mut self, cx: &mut Context<Self>) {
        self.always_on_top = !self.always_on_top;
        let _ = set_own_window_topmost(TRANSLATOR_WINDOW_TITLE, self.always_on_top);
        cx.notify();
    }

    pub(super) fn toggle_clipboard_watch(&mut self, cx: &mut Context<Self>) {
        let next = !self.clipboard_watch.enabled;
        let current_clip = cx.read_from_clipboard().and_then(|item| item.text());
        self.clipboard_watch
            .set_enabled_with_seed(next, current_clip.as_deref());
        self.show_toast(
            if next {
                i18n::t_or_str(
                    "",
                    "已开启剪贴板自动监听，复制文本即刻自动翻译",
                    "Clipboard watch enabled — copied text translates automatically",
                )
            } else {
                i18n::t_or_str("", "已关闭剪贴板自动监听", "Clipboard watch disabled")
            },
            false,
            cx,
        );
    }

    pub(super) fn copy_text_with_feedback(&mut self, tag: &str, text: String, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        self.clipboard_watch.mark_self_copied(&text);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied_tag = Some((tag.to_string(), Instant::now()));
        self.show_toast(
            i18n::t_or_str("", "已复制到剪贴板", "Copied to clipboard"),
            false,
            cx,
        );
    }

    pub(super) fn toggle_speak_tts(&mut self, tag: &str, text: &str, lang: &str, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        if self.speaking_tag.as_deref() == Some(tag) {
            self.stop_tts(cx);
            return;
        }
        self.speaking_tag = Some(tag.to_string());
        if is_ipc_connected() {
            let mut payload = serde_json::Map::new();
            payload.insert("text".into(), json!(text));
            if !lang.trim().is_empty() {
                payload.insert("lang".into(), json!(lang));
            }
            call_rpc("translator", "translate.speakTts", Value::Object(payload), |_| {});
        } else {
            self.show_toast(
                i18n::t_or_str(
                    "",
                    "预览模式：已模拟朗读触发",
                    "Preview mode: TTS playback simulated",
                ),
                false,
                cx,
            );
        }
        let active_tag = tag.to_string();
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(12))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.speaking_tag.as_deref() == Some(active_tag.as_str()) {
                    this.speaking_tag = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn stop_tts(&mut self, cx: &mut Context<Self>) {
        self.speaking_tag = None;
        if is_ipc_connected() {
            call_rpc("translator", "translate.stopTts", json!({}), |_| {});
        }
        cx.notify();
    }

    pub(super) fn toggle_vocab_entry(
        &mut self,
        word: String,
        phonetic: String,
        translation: String,
        note: String,
        cx: &mut Context<Self>,
    ) {
        let w = word.trim().to_string();
        if w.is_empty() {
            return;
        }
        if !is_ipc_connected() {
            if let Some(pos) = self
                .vocab_items
                .iter()
                .position(|v| v.word.eq_ignore_ascii_case(&w))
            {
                self.vocab_items.remove(pos);
                self.show_toast(
                    format!("{}: {w}", i18n::t_or_str("", "已移出生词本", "Removed from vocab")),
                    false,
                    cx,
                );
            } else {
                let next_id = self.vocab_items.len() as u64 + 1;
                self.vocab_items.insert(
                    0,
                    VocabEntry {
                        id: next_id,
                        word: w.clone(),
                        phonetic,
                        translation,
                        note,
                        timestamp: "Now".to_string(),
                    },
                );
                self.show_toast(
                    format!("{}: {w}", i18n::t_or_str("", "已加入生词本", "Saved to vocab")),
                    false,
                    cx,
                );
            }
            return;
        }
        let tx = self.async_tx.clone();
        let word_clone = w.clone();
        call_rpc(
            "translator",
            "translate.toggleVocab",
            json!({
                "word": w,
                "phonetic": phonetic,
                "translation": translation,
                "note": note,
            }),
            move |resp| {
                let saved = resp.get("saved").and_then(Value::as_bool).unwrap_or(false);
                let count = resp.get("count").and_then(Value::as_u64).unwrap_or(0);
                let _ = tx.send(TranslatorAsyncMsg::VocabToggled {
                    word: word_clone,
                    saved,
                    count,
                });
            },
        );
    }

    pub(super) fn export_vocab(&mut self, format: &'static str, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.show_toast(
                i18n::t_or_str(
                    "",
                    "预览模式请通过 Tools3000 主程序导出生词本",
                    "Launch via Tools3000 to export vocab files",
                ),
                true,
                cx,
            );
            return;
        }
        let tx = self.async_tx.clone();
        call_rpc(
            "translator",
            "translate.exportVocab",
            json!({ "format": format }),
            move |resp| {
                let success = resp.get("success").and_then(Value::as_bool).unwrap_or(false);
                let cancelled = resp
                    .get("cancelled")
                    .or_else(|| resp.get("canceled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let path = resp
                    .get("selectedPath")
                    .or_else(|| resp.get("path"))
                    .or_else(|| resp.get("filePath"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let count = resp.get("count").and_then(Value::as_u64).unwrap_or(0);
                let error = resp
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let _ = tx.send(TranslatorAsyncMsg::VocabExported {
                    success,
                    cancelled,
                    path,
                    count,
                    error,
                });
            },
        );
    }

    pub(super) fn clear_history(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.history_items.clear();
            self.show_toast(
                i18n::t_or_str("", "已清空翻译历史", "Translation history cleared"),
                false,
                cx,
            );
            return;
        }
        let tx = self.async_tx.clone();
        call_rpc("translator", "translate.clearHistory", json!({}), move |resp| {
            let ok = resp.get("success").and_then(Value::as_bool).unwrap_or(true);
            let _ = tx.send(TranslatorAsyncMsg::HistoryCleared(ok));
        });
    }

    pub(super) fn open_translate_settings(&mut self) {
        push_host_command(HostUiCommand::ShowSettings {
            page: Some("ocr".to_string()),
            sub_tab: Some("translate".to_string()),
        });
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 区块渲染方法
    // ─────────────────────────────────────────────────────────────────────────

}
