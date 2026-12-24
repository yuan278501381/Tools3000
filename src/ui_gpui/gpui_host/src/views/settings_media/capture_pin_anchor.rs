// ─────────────────────────────────────────────────────────────────────────────
// settings_media/capture_pin_anchor.rs — 贴图缩放与折叠收起统一基点配置卡片
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 贴图缩放与折叠收起统一基点模式 3 档选项（SSOT：对齐 C++ /capture/pinZoomAnchorMode）
pub(super) const PIN_ZOOM_ANCHOR_OPTIONS: &[(&str, &str, &str)] = &[
    ("cursor", "跟随光标位置（默认）", "Follow Cursor (Default)"),
    ("center", "贴图中心", "Pin Center"),
    ("top_left", "左上角", "Top-Left"),
];

/// 将后端返回的 pinZoomAnchorMode 归一化为合法 3 档枚举串（空值/未知值统一回退默认 "cursor"）
pub(super) fn normalize_pin_zoom_anchor_mode(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim) {
        Some("center") => "center",
        Some("top_left") => "top_left",
        _ => "cursor",
    }
}

impl SettingsAppView {
    /// 贴图缩放与折叠收起基点单行设置卡片（跟随光标位置 / 贴图中心 / 左上角，修改后 0ms 生效）
    pub(super) fn render_pin_zoom_anchor_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let current_mode = normalize_pin_zoom_anchor_mode(
            self.domains
                .get("capture")
                .and_then(|c| c.get("pinZoomAnchorMode"))
                .and_then(Value::as_str),
        );

        let label_block = v_flex()
            .flex_1()
            .min_w_0()
            .items_start_dir()
            .gap(px(2.5))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(px(7.0))
                    .child(lucide_svg("crosshair", 14.5).flex_shrink_0().text_color(pal.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::t_or(
                                "",
                                "贴图缩放与收起基点",
                                "Pin Zoom & Fold Anchor",
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_start_dir()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(crate::typography::spx(18.0))
                    .text_color(pal.text_muted)
                    .child(i18n::t_or(
                        "",
                        "同时作用于滚轮/快捷键缩放与折叠收起缩略图（光标在贴图外时自动按贴图中心处理）",
                        "Applies to wheel/shortcut zoom and folding into thumbnails (falls back to center when cursor is outside)",
                    )),
            );

        let segmented_ctrl = segmented_track(pal)
            .flex_wrap()
            .when(is_narrow, |el| el.max_w_full())
            .children(PIN_ZOOM_ANCHOR_OPTIONS.iter().enumerate().map(
                |(idx, &(opt_val, zh_lbl, en_lbl))| {
                    let active = current_mode == opt_val;
                    let label = i18n::t_or_str("", zh_lbl, en_lbl);
                    segmented_item(
                        SharedString::from(format!("cap-pin-zoom-anchor-{idx}")),
                        label.clone(),
                        active,
                        24.0,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let cur = normalize_pin_zoom_anchor_mode(
                            this.domains
                                .get("capture")
                                .and_then(|c| c.get("pinZoomAnchorMode"))
                                .and_then(Value::as_str),
                        );
                        if cur == opt_val {
                            return;
                        }
                        let dom = this
                            .domains
                            .entry("capture".to_string())
                            .or_insert_with(|| json!({}));
                        write_dotted_value(dom, "pinZoomAnchorMode", json!(opt_val));
                        let toast_msg = fmt_bilingual(
                            "已将贴图缩放与收起基点设为：{{mode}}",
                            "Pin zoom & fold anchor set to: {{mode}}",
                            &[("mode", label.as_str())],
                        );
                        this.invoke_host_action_and_refresh(
                            "capture.updateSettings",
                            json!({ "pinZoomAnchorMode": opt_val }),
                            toast_msg,
                            "capture",
                            cx,
                        );
                    }))
                },
            ));

        let card = elevated_card(pal).px(px(16.0)).py(px(13.0));
        if is_narrow {
            card.gap(px(10.0))
                .child(label_block)
                .child(h_dir().w_full().min_w_0().items_center().child(segmented_ctrl))
        } else {
            card.child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(label_block)
                    .child(div().flex_shrink_0().child(segmented_ctrl)),
            )
        }
    }
}

#[cfg(test)]
mod pin_zoom_anchor_tests {
    use super::{normalize_pin_zoom_anchor_mode, PIN_ZOOM_ANCHOR_OPTIONS};

    #[test]
    fn pin_zoom_anchor_mode_normalizes_and_defaults_to_cursor() {
        assert_eq!(normalize_pin_zoom_anchor_mode(None), "cursor");
        assert_eq!(normalize_pin_zoom_anchor_mode(Some("")), "cursor");
        assert_eq!(normalize_pin_zoom_anchor_mode(Some("cursor")), "cursor");
        assert_eq!(normalize_pin_zoom_anchor_mode(Some(" center ")), "center");
        assert_eq!(normalize_pin_zoom_anchor_mode(Some("top_left")), "top_left");
        assert_eq!(normalize_pin_zoom_anchor_mode(Some("bogus")), "cursor");

        let values: Vec<&str> = PIN_ZOOM_ANCHOR_OPTIONS.iter().map(|opt| opt.0).collect();
        assert_eq!(values, vec!["cursor", "center", "top_left"]);
    }
}
