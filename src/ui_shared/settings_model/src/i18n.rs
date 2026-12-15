// ─────────────────────────────────────────────────────────────────────────────
// i18n.rs — 全栈 16 语种编译期零 I/O 词典、BiDi 隔离插值、自定义包热覆盖与离线发布日志
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{BTreeMap, HashMap};
use tools3000_design_tokens::{is_rtl_locale, normalize_locale_code, resolve_locale_with_hint};

include!(concat!(env!("OUT_DIR"), "/generated_settings_i18n.rs"));
include!(concat!(env!("OUT_DIR"), "/generated_changelog.rs"));

/// Unicode LRI (Left-to-Right Isolate, U+2066) 与 PDI (Pop Directional Isolate, U+2069)
/// 参考 W3C UAX #9 与 ICU 规范：在阿拉伯语等 RTL 语境下隔离文件路径、快捷键、版本号、URL 与数字令牌，
/// 彻底杜绝 `C:\Users\...`、`Ctrl+Shift+A` 或 `v1.7.0` 出现双向算法倒序乱飞。
const LRI: char = '\u{2066}';
const PDI: char = '\u{2069}';

/// 判断值是否属于在 RTL 语境中应强制保持 LTR 顺序的技术/数字/拉丁令牌
pub fn should_ltr_isolate_in_rtl(val: &str) -> bool {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut has_strong_ltr_or_digit = false;
    for ch in trimmed.chars() {
        // 含阿拉伯/希伯来字符则保留自然 RTL 流，不强制翻转
        if ('\u{0590}'..='\u{08FF}').contains(&ch)
            || ('\u{FB50}'..='\u{FDFF}').contains(&ch)
            || ('\u{FE70}'..='\u{FEFF}').contains(&ch)
        {
            return false;
        }
        if ch.is_ascii_alphanumeric() || ch == '\\' || ch == '/' || ch == ':' || ch == '+' {
            has_strong_ltr_or_digit = true;
        }
    }
    has_strong_ltr_or_digit
}

/// 使用 UAX #9 LRI..PDI 包裹技术令牌（供 `<CodeBadge>`、快捷键、路径、版本号在阿语 RTL 中使用）
pub fn wrap_bidi_ltr_isolate(val: &str) -> String {
    if val.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(val.len() + 6);
    out.push(LRI);
    out.push_str(val);
    out.push(PDI);
    out
}

/// 统一模板插值器：支持 `{{name}}` 命名占位符与 `{0}`/`{}` 位置占位符；
/// 在 `is_rtl == true` 时自动对数字/路径/快捷键/拉丁技术令牌施加 LRI..PDI BiDi 隔离。
pub fn format_interpolated(template: &str, args: &[(&str, &str)], is_rtl: bool) -> String {
    if args.is_empty() {
        return template.to_string();
    }
    let mut out = template.to_string();
    for (idx, &(name, raw_val)) in args.iter().enumerate() {
        let val = if is_rtl && should_ltr_isolate_in_rtl(raw_val) {
            wrap_bidi_ltr_isolate(raw_val)
        } else {
            raw_val.to_string()
        };
        if !name.is_empty() {
            let named = format!("{{{{{name}}}}}");
            if out.contains(&named) {
                out = out.replace(&named, &val);
            }
            let single = format!("{{{name}}}");
            if out.contains(&single) {
                out = out.replace(&single, &val);
            }
        }
        let pos = format!("{{{idx}}}");
        if out.contains(&pos) {
            out = out.replace(&pos, &val);
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct SettingsI18n {
    pub code: String,
    pub rtl: bool,
    pub custom_overrides: HashMap<String, String>,
}

impl SettingsI18n {
    pub fn from_tag(tag: &str) -> Self {
        let norm = normalize_locale_code(tag);
        let rtl = is_rtl_locale(norm);
        Self {
            code: norm.to_string(),
            rtl,
            custom_overrides: HashMap::new(),
        }
    }

    pub fn from_tag_with_hint(
        configured: &str,
        resolved_hint: Option<&str>,
        rtl_override: Option<bool>,
        overrides: HashMap<String, String>,
    ) -> Self {
        let norm = resolve_locale_with_hint(configured, resolved_hint);
        let rtl = rtl_override.unwrap_or_else(|| is_rtl_locale(norm));
        Self {
            code: norm.to_string(),
            rtl,
            custom_overrides: overrides,
        }
    }

    pub fn with_overrides(tag: &str, rtl_override: Option<bool>, overrides: HashMap<String, String>) -> Self {
        Self::from_tag_with_hint(tag, None, rtl_override, overrides)
    }

    pub fn is_zh(&self) -> bool {
        self.code == "zh" || self.code == "zh-TW"
    }

    pub fn is_tw(&self) -> bool {
        self.code == "zh-TW"
    }

    pub fn pick<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.is_zh() { zh } else { en }
    }

    /// 四级零分配查表（不含自定义覆盖层，适用于需要 `&'a str` 借用的热路径；优先请用 `t_owned`）
    pub fn t<'a>(&self, key: &str, fallback: &'a str) -> &'a str {
        if !key.is_empty() {
            let hit = lookup_builtin(&self.code, key);
            if !hit.is_empty() {
                return hit;
            }
            let en = lookup_builtin("en", key);
            if !en.is_empty() {
                return en;
            }
        }
        fallback
    }

    /// 完整四级查表：`custom_overrides[key] -> builtin[active_code][key] -> builtin["en"][key] -> fallback`
    pub fn t_owned(&self, key: &str, fallback: &str) -> String {
        if !key.is_empty() {
            if let Some(ov) = self.custom_overrides.get(key) {
                if !ov.is_empty() {
                    return ov.clone();
                }
            }
        }
        self.t(key, fallback).to_string()
    }

    /// 带参数插值与 RTL BiDi 隔离的四级查表
    pub fn t_fmt(&self, key: &str, fallback: &str, args: &[(&str, &str)]) -> String {
        let tmpl = self.t_owned(key, fallback);
        format_interpolated(&tmpl, args, self.rtl)
    }

    /// 通过唯一事实源中文反查键，再走四级覆盖链路输出目标语种译文（适用于动态/回退文案零漏译）
    pub fn translate_zh(&self, zh: &str) -> String {
        if let Some(key) = lookup_key_by_zh(zh) {
            return self.t_owned(key, zh);
        }
        zh.to_string()
    }

    /// 按 `key` 优先查 16 语种词典，未命中时按当前语种智能回退至 `fallback_zh`（中文）或 `fallback_en`（其他语种）
    pub fn t_or_bilingual(&self, key: &str, fallback_zh: &str, fallback_en: &str) -> String {
        if !key.is_empty() {
            if let Some(ov) = self.custom_overrides.get(key) {
                if !ov.is_empty() {
                    return ov.clone();
                }
            }
            let hit = lookup_builtin(&self.code, key);
            if !hit.is_empty() {
                return hit.to_string();
            }
            let en = lookup_builtin("en", key);
            if !en.is_empty() {
                return en.to_string();
            }
        }
        // 尝试用中文原文反查 16 语种唯一事实源（例如已在 i18n/locales/*.json 存在的相同文案）
        if !fallback_zh.is_empty() {
            if let Some(auto_key) = lookup_key_by_zh(fallback_zh) {
                return self.t_owned(auto_key, fallback_en);
            }
        }
        if self.code == "zh" {
            fallback_zh.to_string()
        } else if !fallback_en.is_empty() {
            fallback_en.to_string()
        } else {
            fallback_zh.to_string()
        }
    }

    /// 导出指定基准语种全量 UI 词条（与当前自定义覆盖合并时可用于 `.t3klang.json` 完整导出）
    pub fn export_entries(base_locale: &str) -> BTreeMap<String, String> {
        export_all_entries_for_locale(normalize_locale_code(base_locale))
    }

    /// 面向设置中心顶部栏、三档视图模式（简洁 / 标准 / 高级）、侧边栏与高频通用微文案（全 16 语种优先走字典）
    pub fn ui_label(&self, token: &str) -> &'static str {
        let mapped_key = match token {
            "search_placeholder" => "sidebar.searchPlaceholder",
            "modified_only" => "sidebar.modifiedOnly",
            "reset_default" => "common.resetDefault",
            "modified_badge" => "common.modified",
            "feedback_entry" => "nav.feedback",
            "guide_entry" => "onboarding.title",
            "theme_light" => "general.themeLight",
            "theme_dark" => "general.themeDark",
            "theme_system" => "general.themeSystem",
            "lang_auto" => "general.languageAuto",
            "accent_color" => "general.accentColor",
            "hotkey_clear" => "hotkey.clear",
            "hotkey_exclusions" => "hotkeyExclusion.title",
            "apply_btn" => "common.save",
            "cancel_btn" => "common.cancel",
            "confirm_btn" => "common.confirm",
            "close_btn" => "common.close",
            "add_btn" => "common.add",
            "edit_btn" => "common.edit",
            "delete_btn" => "common.delete",
            "browse_btn" => "common.browse",
            "open_dir_btn" => "common.openFolder",
            "refresh_btn" => "common.refresh",
            _ => "",
        };
        if !mapped_key.is_empty() {
            let hit = lookup_builtin(&self.code, mapped_key);
            if !hit.is_empty() {
                return hit;
            }
        }
        let zh = self.code == "zh";
        let tw = self.code == "zh-TW";
        match token {
            "search_placeholder" => {
                if zh { "搜索设置项、模块或快捷键... (Ctrl+K)" }
                else if tw { "搜尋設定項目、模組或快速鍵... (Ctrl+K)" }
                else { "Search settings, modules, or shortcuts... (Ctrl+K)" }
            }
            "modified_only" => {
                if zh { "仅看已修改" } else if tw { "僅看已修改" } else { "Modified Only" }
            }
            "view_mode_simple" => {
                if zh { "简洁" } else if tw { "簡潔" } else { "Simple" }
            }
            "view_mode_standard" => {
                if zh { "标准" } else if tw { "標準" } else { "Standard" }
            }
            "view_mode_advanced" => {
                if zh { "高级" } else if tw { "進階" } else { "Advanced" }
            }
            "view_mode_tooltip" => {
                if zh { "切换设置展示层级（简洁 / 标准 / 高级），不影响任何功能模块的启用或停用" }
                else if tw { "切換設定顯示層級（簡潔 / 標準 / 進階），不影響任何功能模組的啟用或停用" }
                else { "Switch settings detail level (Simple / Standard / Advanced) without changing enabled modules" }
            }
            "expand_advanced" => {
                if zh { "展开高级选项" } else if tw { "展開進階選項" } else { "Show Advanced Options" }
            }
            "collapse_advanced" => {
                if zh { "收起高级选项" } else if tw { "收起進階選項" } else { "Hide Advanced Options" }
            }
            "reset_default" => {
                if zh { "恢复默认" } else if tw { "恢復預設" } else { "Reset" }
            }
            "modified_badge" => {
                if zh { "已修改" } else if tw { "已修改" } else { "Modified" }
            }
            "feedback_entry" => {
                if zh { "问题反馈" } else if tw { "問題回饋" } else { "Feedback" }
            }
            "guide_entry" => {
                if zh { "使用引导" } else if tw { "使用導覽" } else { "Quick Guide" }
            }
            "disabled_modules_group" => {
                if zh { "已停用的功能模块" } else if tw { "已停用的功能模組" } else { "Disabled Modules" }
            }
            "enable_and_open" => {
                if zh { "启用并打开" } else if tw { "啟用並開啟" } else { "Enable & Open" }
            }
            "saved_toast" => {
                if zh { "设置已保存并立即生效" } else if tw { "設定已儲存並立即生效" } else { "Settings saved and applied" }
            }
            "save_failed_toast" => {
                if zh { "保存失败，请检查后端状态" } else if tw { "儲存失敗，請檢查後端狀態" } else { "Failed to save setting" }
            }
            "theme_light" => if zh { "浅色" } else if tw { "淺色" } else { "Light" },
            "theme_dark" => if zh { "深色" } else if tw { "深色" } else { "Dark" },
            "theme_system" => if zh { "跟随系统" } else if tw { "跟隨系統" } else { "System" },
            "lang_auto" => if zh { "跟随系统" } else if tw { "跟隨系統" } else { "Auto (System)" },
            "accent_color" => if zh { "主题强调色" } else if tw { "主題強調色" } else { "Accent Color" },
            "admin_badge" => if zh { "管理员" } else if tw { "管理員" } else { "Admin" },
            "group_system" => if zh { "系统" } else if tw { "系統" } else { "SYSTEM" },
            "group_core" => if zh { "效率工具" } else if tw { "效率工具" } else { "CORE TOOLS" },
            "group_insights" => if zh { "统计与关于" } else if tw { "統計與關於" } else { "INSIGHTS" },
            "search_empty" => if zh { "未找到匹配的设置项或模块" } else if tw { "找不到相符的設定項目或模組" } else { "No matching settings or modules" },
            "hotkey_recording" => if zh { "请按下快捷键... (Esc 取消)" } else if tw { "請按下快速鍵... (Esc 取消)" } else { "Press shortcut... (Esc to cancel)" },
            "hotkey_unbound" => if zh { "未绑定" } else if tw { "未綁定" } else { "Unbound" },
            "hotkey_clear" => if zh { "清除" } else if tw { "清除" } else { "Clear" },
            "hotkey_exclusions" => if zh { "排除应用" } else if tw { "排除應用程式" } else { "Exclusions" },
            "apply_btn" => if zh { "保存" } else if tw { "儲存" } else { "Save" },
            "cancel_btn" => if zh { "取消" } else if tw { "取消" } else { "Cancel" },
            "confirm_btn" => if zh { "确认" } else if tw { "確認" } else { "Confirm" },
            "close_btn" => if zh { "关闭" } else if tw { "關閉" } else { "Close" },
            "add_btn" => if zh { "新增" } else if tw { "新增" } else { "Add" },
            "edit_btn" => if zh { "编辑" } else if tw { "編輯" } else { "Edit" },
            "delete_btn" => if zh { "删除" } else if tw { "刪除" } else { "Delete" },
            "browse_btn" => if zh { "浏览..." } else if tw { "瀏覽..." } else { "Browse..." },
            "open_dir_btn" => if zh { "打开目录" } else if tw { "開啟資料夾" } else { "Open Folder" },
            "refresh_btn" => if zh { "刷新" } else if tw { "重新整理" } else { "Refresh" },
            _ => "",
        }
    }
}

pub const SUPPORTED_LANGUAGES: &[(&str, &str, &str)] = &[
    ("zh", "ZH", "简体中文"),
    ("zh-TW", "TW", "繁體中文"),
    ("en", "EN", "English"),
    ("ja", "JA", "日本語"),
    ("ko", "KO", "한국어"),
    ("de", "DE", "Deutsch"),
    ("fr", "FR", "Français"),
    ("es", "ES", "Español"),
    ("ru", "RU", "Русский"),
    ("pt-BR", "PT", "Português"),
    ("pl", "PL", "Polski"),
    ("tr", "TR", "Türkçe"),
    ("vi", "VI", "Tiếng Việt"),
    ("it", "IT", "Italiano"),
    ("id", "ID", "Indonesia"),
    ("ar", "AR", "العربية"),
];

pub fn language_native_name(code: &str) -> &'static str {
    SUPPORTED_LANGUAGES
        .iter()
        .find(|(c, _, _)| *c == code)
        .map(|(_, _, n)| *n)
        .unwrap_or("English")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i18n_contains_zero_geek_wording_and_covers_all_16_locales() {
        let zh = SettingsI18n::from_tag("zh");
        let en = SettingsI18n::from_tag("en");
        let ar = SettingsI18n::from_tag("ar");
        let de = SettingsI18n::from_tag("de");
        for tok in [
            "view_mode_simple",
            "view_mode_standard",
            "view_mode_advanced",
            "view_mode_tooltip",
            "expand_advanced",
            "feedback_entry",
            "guide_entry",
        ] {
            let z = zh.ui_label(tok);
            let e = en.ui_label(tok);
            assert!(!z.is_empty() && !e.is_empty(), "empty token: {tok}");
            assert!(!z.contains("极客"), "forbidden wording '极客' found in {tok}: {z}");
        }
        assert_eq!(SUPPORTED_LANGUAGES.len(), 16);
        assert!(ar.rtl);
        assert!(!de.rtl);
        assert!(!zh.t("nav.settings", "").is_empty());
        assert!(!en.t("feedback.attachLogs", "").is_empty());
        // 验证全量 51 命名空间均被自动采集（含先前漏采的 search / quicklook / performancePage / dialog / changelog）
        assert!(all_builtin_keys().len() >= 4800, "expected >=4800 keys, got {}", all_builtin_keys().len());
        assert!(!lookup_builtin("de", "search.placeholder").is_empty());
        assert!(!lookup_builtin("ar", "quicklook.emptyTitle").is_empty());
        assert!(!lookup_builtin("ja", "changelog.upgradeTitle").is_empty());
        assert!(!lookup_builtin("ru", "performancePage.lifecycleGroup").is_empty());
        assert!(!lookup_builtin("fr", "dialog.title").is_empty());
    }

    #[test]
    fn custom_overrides_and_rtl_bidi_isolation_and_full_export_work() {
        let mut ov = HashMap::new();
        ov.insert("common.save".to_string(), "Save Custom".to_string());
        let custom = SettingsI18n::from_tag_with_hint("custom:my_pack", Some("ar"), Some(true), ov);
        assert_eq!(custom.code, "ar");
        assert!(custom.rtl);
        assert_eq!(custom.t_owned("common.save", "fallback"), "Save Custom");

        // RTL 下对技术令牌 (路径/快捷键/版本号) 自动施加 LRI..PDI 隔离
        let formatted = format_interpolated("المسار: {{path}} ({{ver}})", &[("path", "C:\\Tools3000"), ("ver", "v1.7.0")], true);
        assert!(formatted.contains("\u{2066}C:\\Tools3000\u{2069}"));
        assert!(formatted.contains("\u{2066}v1.7.0\u{2069}"));

        // 全量导出用于 .t3klang.json
        let exported = SettingsI18n::export_entries("en");
        assert!(exported.len() >= 4800);
        assert!(exported.contains_key("common.save"));
    }
}
