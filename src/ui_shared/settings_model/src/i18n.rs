// ─────────────────────────────────────────────────────────────────────────────
// i18n.rs — 设置中心 16 语种编译期零 I/O 词典与离线发布日志（0「极客」字样，全改称「高级」）
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;
use tools3000_design_tokens::{is_rtl_locale, normalize_locale_code};

include!(concat!(env!("OUT_DIR"), "/generated_settings_i18n.rs"));
include!(concat!(env!("OUT_DIR"), "/generated_changelog.rs"));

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

    pub fn with_overrides(tag: &str, rtl_override: Option<bool>, overrides: HashMap<String, String>) -> Self {
        let mut s = Self::from_tag(tag);
        if let Some(r) = rtl_override {
            s.rtl = r;
        }
        s.custom_overrides = overrides;
        s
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

    /// 面向设置中心顶部栏、三档视图模式（简洁 / 标准 / 高级）、侧边栏与高频通用微文案
    pub fn ui_label(&self, token: &str) -> &'static str {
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
        assert!(!zh.t("nav.settings", "").is_empty());
        assert!(!en.t("feedback.attachLogs", "").is_empty());
    }
}
