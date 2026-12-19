//! Presentation preferences shared by Rust UIs. No network or provider settings.
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionProfile {
    Global,
    MainlandChina,
    Japan,
}

impl RegionProfile {
    pub fn from_general(general: Option<&Value>) -> Self {
        let field = |key: &str| general.and_then(|v| v.get(key)).and_then(Value::as_str);
        // A local selection is immediately visible while the settings RPC is pending.
        let code = match field("regionPreference") {
            Some("auto") => field("automaticRegion"),
            Some(code) => Some(code),
            None => field("resolvedRegion"),
        };
        match code {
            Some("CN") => Self::MainlandChina,
            Some("JP") => Self::Japan,
            _ => Self::Global,
        }
    }

    pub fn app_sample(self, language: &str) -> &'static str {
        match self {
            Self::MainlandChina if language == "zh" => "微信 / VS Code",
            Self::MainlandChina => "WeChat / VS Code",
            Self::Japan => "LINE / VS Code",
            Self::Global => "Discord / VS Code",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn region_preference_updates_only_one_field_and_has_localized_choices() {
        let def = crate::find_setting_by_id("gen-region").unwrap();
        for code in ["auto", "CN", "global", "JP"] {
            let normalized = crate::normalize_setting_value(def, json!(code));
            let (method, patch) = crate::build_domain_update_rpc(def, normalized).unwrap();
            assert_eq!(method, "general.updateSettings");
            assert_eq!(patch, json!({"regionPreference": code}));
        }
        for language in [
            "zh", "zh-TW", "en", "ja", "ko", "fr", "es", "de", "ru", "ar", "pt-BR", "tr", "pl",
            "it", "vi", "id",
        ] {
            let i18n = crate::SettingsI18n::with_overrides(language, None, Default::default());
            for (text, key) in [
                (def.fallback_zh, "general.regionPreference"),
                (def.desc_fallback_zh, "general.regionDescription"),
            ] {
                assert_eq!(
                    i18n.translate_zh(text),
                    crate::lookup_builtin(language, key)
                );
            }
            for choice in def.choices {
                assert!(!crate::lookup_builtin(language, choice.label_key).is_empty());
            }
        }
    }

    #[test]
    fn region_and_display_language_are_independent() {
        let mut g =
            json!({"regionPreference":"CN", "automaticRegion":"JP", "resolvedLanguage":"en"});
        let profile = RegionProfile::from_general(Some(&g));
        assert_eq!(profile.app_sample("en"), "WeChat / VS Code");
        assert_eq!(profile.app_sample("zh"), "微信 / VS Code");
        g["regionPreference"] = json!("auto");
        assert_eq!(RegionProfile::from_general(Some(&g)), RegionProfile::Japan);
        g["regionPreference"] = json!("global");
        assert_eq!(
            RegionProfile::from_general(Some(&g)).app_sample("zh"),
            "Discord / VS Code"
        );
        assert_eq!(RegionProfile::from_general(None), RegionProfile::Global);
    }
}
