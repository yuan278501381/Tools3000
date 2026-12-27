// ─────────────────────────────────────────────────────────────────────────────
// settings_media/capture_sidecar.rs — 可编辑标注图层缓存统计与一键清理控件
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(super) fn extract_editable_layers_stats(val: &Value) -> (u64, u64) {
    let entries = val
        .get("entryCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let bytes = val
        .get("totalBytes")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    (entries, bytes)
}

impl SettingsAppView {
    /// 紧跟在「保留已标注截图的可编辑图层」开关下方的本地图层缓存统计与一键清理微晶条
    pub(in crate::views::settings_view) fn render_capture_editable_layers_cache_strip(
        &mut self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (entry_count, total_bytes) = extract_editable_layers_stats(&self.media_todo.editable_layers_stats);
        let size_str = format_bytes_human(total_bytes);
        let count_str = entry_count.to_string();
        let summary_text = if entry_count > 0 || total_bytes > 0 {
            i18n::tf(
                "capture.editableLayersCacheSummary",
                &[("count", count_str.as_str()), ("size", size_str.as_str())],
            )
        } else {
            i18n::t("capture.editableLayersCacheEmpty")
        };

        let is_empty = entry_count == 0 && total_bytes == 0;

        h_dir()
            .w_full()
            .min_w_0()
            .px(px(11.0))
            .py(px(8.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(10.0))
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(7.0))
                    .child(
                        lucide_svg("layers", 13.5)
                            .flex_shrink_0()
                            .text_color(if is_empty { pal.text_muted } else { pal.accent_text }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(i18n::t("capture.editableLayersCacheLabel")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .tabular_nums()
                            .text_color(pal.text_muted)
                            .child(summary_text),
                    ),
            )
            .child(
                std_button(
                    "cap-clear-editable-layers-btn",
                    i18n::t("capture.clearEditableLayersBtn"),
                    BTN_H_COMPACT,
                )
                .outline()
                .flex_shrink_0()
                .disabled(is_empty)
                .icon(t3k_btn_icon("trash-2"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.call_rpc_media_cb(
                        "capture.clearEditableLayers",
                        json!({}),
                        8000,
                        window,
                        cx,
                        |view, resp, _, cx| {
                            let cleared_count = resp
                                .get("clearedCount")
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            let cleared_bytes = resp
                                .get("clearedBytes")
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            view.media_todo.editable_layers_stats = json!({
                                "entryCount": 0,
                                "totalBytes": 0,
                            });
                            let msg = if cleared_count > 0 || cleared_bytes > 0 {
                                let cnt_s = cleared_count.to_string();
                                let sz_s = format_bytes_human(cleared_bytes);
                                i18n::tf_str(
                                    "capture.clearEditableLayersDone",
                                    &[("count", cnt_s.as_str()), ("size", sz_s.as_str())],
                                )
                            } else {
                                i18n::t_str("capture.clearEditableLayersNone")
                            };
                            view.toast_text = Some((msg, false));
                            view.fetch_rpc_into(
                                "_editable_layers_stats",
                                "capture.getEditableLayersStats",
                                json!({}),
                                cx,
                            );
                        },
                    );
                })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_editable_layers_stats_parses_defaults_and_valid_values() {
        assert_eq!(extract_editable_layers_stats(&json!({})), (0, 0));
        assert_eq!(
            extract_editable_layers_stats(&json!({"entryCount": 14, "totalBytes": 5_242_880})),
            (14, 5_242_880)
        );
    }
}
