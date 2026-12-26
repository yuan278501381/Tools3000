use super::*;

const SELECTION_BORDER_COLORS: &[(u32, &str)] = &[
    (0xFFFFFF, "capture.selectionWhite"),
    (0x3B82F6, "capture.selectionBlue"),
    (0x10B981, "capture.selectionGreen"),
    (0xF97316, "capture.selectionOrange"),
    (0xEF4444, "capture.selectionRed"),
    (0x8B5CF6, "capture.selectionPurple"),
];

impl SettingsAppView {
    pub(in crate::views::settings_view) fn render_selection_border_colors(
        &mut self,
        def: &'static SettingDef,
        value: &str,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let current = parse_hex_color(value).unwrap_or(0xFFFFFF);
        let custom_input = self.ensure_setting_input(def, value, window, cx);
        let custom_input_apply = custom_input.clone();
        let custom = !SELECTION_BORDER_COLORS.iter().any(|&(color, _)| color == current);
        let choices = SELECTION_BORDER_COLORS
            .iter()
            .map(|&(color, key)| (Some(color), key))
            .chain(std::iter::once((None, "capture.selectionCustom")));

        h_dir()
            .w_full()
            .items_center()
            .flex_wrap()
            .gap(px(8.0))
            .children(choices.map(|(preset, key)| {
                let label = i18n::t(key);
                let selected = preset.map_or(custom, |color| color == current);
                let color = preset.unwrap_or(current);
                let dot = div().size(px(20.0)).rounded(px(99.0))
                    .flex().items_center().justify_center().border_1().border_color(pal.border_subtle)
                    .when(preset.is_some() || selected, |dot| {
                        dot.bg(crate::theme_bridge::calibrated_rgb(color))
                    })
                    .when(preset.is_none() && !selected, |dot| {
                        dot.bg(gpui_kit::linear_gradient(
                            135.0,
                            gpui_kit::linear_color_stop(rgb(0x0EA5E9), 0.0),
                            gpui_kit::linear_color_stop(rgb(0xDB2777), 1.0),
                        ))
                        .child(lucide_svg("palette", 14.0).text_color(rgb(0xFFFFFF)))
                    })
                    .when(selected, |dot| {
                        let contrast = super::super::pages_control::contrast_text_hex_for_bg(color);
                        dot.child(lucide_svg("check", 14.0).text_color(rgb(contrast)))
                    });
                div()
                    .id(key)
                    .size(px(28.0))
                    .rounded(px(99.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(selected, |item| item.border_2().border_color(pal.accent))
                    .when(!selected, |item| {
                        item.border_1()
                            .border_color(gpui_kit::transparent_black())
                            .hover(move |style| style.border_color(pal.border_strong))
                    })
                    .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(color) = preset {
                            view.commit_setting(def, json!(format!("#{color:06X}")), cx);
                        }
                    }))
                    .child(dot)
            }))
            .child(
                h_dir()
                    .gap(px(4.0))
                    .items_center()
                    .child(div().w(px(108.0)).child(t3k_input(&custom_input, BTN_H_COMPACT)))
                    .child(
                        std_button(
                            SharedString::from(format!("col-apply-{}", def.id)),
                            i18n::t_or("common.apply", "应用", "Apply"),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let next = custom_input_apply.read(cx).value().trim().to_string();
                            if let Some(color) = parse_hex_color(&next) {
                                this.commit_setting(def, json!(format!("#{color:06X}")), cx);
                            }
                        })),
                    )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_border_colors_round_trip_through_hex() {
        assert_eq!(SELECTION_BORDER_COLORS.len(), 6);
        for &(color, key) in SELECTION_BORDER_COLORS {
            assert_eq!(parse_hex_color(&format!("#{color:06X}")), Some(color));
            for &(locale, _, _) in tools3000_settings_model::i18n::SUPPORTED_LANGUAGES {
                assert!(!tools3000_settings_model::lookup_builtin(locale, key).is_empty());
            }
        }
    }
}
