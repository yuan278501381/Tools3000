// ─────────────────────────────────────────────────────────────────────────────
// translator_zh_convert.rs — 独立翻译工作台离线 OpenCC 简繁互转辅助模块
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    div, px, App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use serde_json::Value;

use crate::assets_icons::lucide_svg;
use crate::i18n;
use crate::theme_bridge::GpuiPalette;
use crate::typography::TYPE_CAPTION;
use crate::ui_primitives::R_CONTROL;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZhConvertRpcOutcome {
    pub success: bool,
    pub changed: bool,
    pub text: String,
    pub target_script: String,
    pub dictionary_loaded: bool,
}

pub fn parse_zh_convert_response(resp: &Value) -> ZhConvertRpcOutcome {
    let success = resp.get("success").and_then(Value::as_bool).unwrap_or(false);
    let changed = resp.get("changed").and_then(Value::as_bool).unwrap_or(false);
    let text = resp
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let target_script = resp
        .get("targetScript")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let dictionary_loaded = resp
        .get("dictionaryLoaded")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    ZhConvertRpcOutcome {
        success,
        changed,
        text,
        target_script,
        dictionary_loaded,
    }
}

pub fn format_zh_convert_card_title(outcome: &ZhConvertRpcOutcome) -> String {
    let is_trad = outcome.target_script.eq_ignore_ascii_case("traditional");
    if outcome.dictionary_loaded {
        if is_trad {
            i18n::t_or_str("translate.zhConvertOpenCcTrad", "OpenCC · 离线转繁体", "OpenCC · To Traditional")
        } else {
            i18n::t_or_str("translate.zhConvertOpenCcSimp", "OpenCC · 离线转简体", "OpenCC · To Simplified")
        }
    } else if is_trad {
        i18n::t_or_str("translate.zhConvertOfflineTrad", "离线简繁 · 转繁体", "Offline · To Traditional")
    } else {
        i18n::t_or_str("translate.zhConvertOfflineSimp", "离线简繁 · 转简体", "Offline · To Simplified")
    }
}

pub fn format_zh_convert_toast(outcome: &ZhConvertRpcOutcome) -> (String, bool) {
    if !outcome.success {
        return (
            i18n::t_or_str("translate.zhConvertFailed", "离线简繁互转失败", "Offline script conversion failed"),
            true,
        );
    }
    if !outcome.changed {
        return (
            i18n::t_or_str(
                "translate.zhConvertUnchanged",
                "当前文本无需简繁转换",
                "Text does not need Simplified/Traditional conversion",
            ),
            false,
        );
    }
    if outcome.target_script.eq_ignore_ascii_case("traditional") {
        (
            i18n::t_or_str("translate.zhConvertToTradToast", "已离线转换为繁体中文", "Converted to Traditional Chinese offline"),
            false,
        )
    } else {
        (
            i18n::t_or_str("translate.zhConvertToSimpToast", "已离线转换为简体中文", "Converted to Simplified Chinese offline"),
            false,
        )
    }
}

pub fn render_zh_convert_button<F>(
    pal: GpuiPalette,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let tip = i18n::t_or(
        "translate.zhConvertTip",
        "OpenCC 离线简繁互转（自动检测繁/简）",
        "Offline OpenCC Simplified/Traditional conversion",
    );
    div()
        .id("tr-src-zh-convert")
        .h(px(26.0))
        .px(px(7.0))
        .rounded(px(R_CONTROL))
        .flex()
        .items_center()
        .gap(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(pal.wash_strong))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .on_click(on_click)
        .child(lucide_svg("globe", 13.0).text_color(pal.text_secondary))
        .child(
            div()
                .text_size(crate::typography::fpx(TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_secondary)
                .child(i18n::t_or("translate.zhConvertBtn", "简繁", "S/T")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_opencc_rpc_response_correctly() {
        let resp = json!({
            "success": true,
            "changed": true,
            "text": "軟體工程與記憶體",
            "targetScript": "traditional",
            "dictionaryLoaded": true
        });
        let parsed = parse_zh_convert_response(&resp);
        assert!(parsed.success);
        assert!(parsed.changed);
        assert_eq!(parsed.text, "軟體工程與記憶體");
        assert_eq!(parsed.target_script, "traditional");
        assert!(parsed.dictionary_loaded);
    }

    #[test]
    fn handles_unchanged_text_gracefully() {
        let resp = json!({
            "success": true,
            "changed": false,
            "text": "Hello 123",
            "targetScript": "unknown",
            "dictionaryLoaded": true
        });
        let parsed = parse_zh_convert_response(&resp);
        assert!(parsed.success);
        assert!(!parsed.changed);
        let (_, is_err) = format_zh_convert_toast(&parsed);
        assert!(!is_err);
    }
}
