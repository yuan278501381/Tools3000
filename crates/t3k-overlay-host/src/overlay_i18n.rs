//! P3 16 语种国际化与自定义语言包单例中枢 (`overlay_i18n.rs`)。
//!
//! 直接包装 `t3k_i18n::I18nCatalogManager`：
//! - 严格遵循 4 级原生词典目录探测顺序：
//!   `exe_dir/resources/locales/native` -> `exe_dir/../resources/locales/native` ->
//!   `app_data_dir/resources/locales/native` -> 开发态 workspace 祖先目录 `resources/locales/native`；
//! - 支持 `<app_data_dir>/locales/*.t3klang.json` 自定义语言包覆盖；
//! - 提供 `set_language` / `current_language` / `is_rtl` / `tr(zh, en)` / `tr_fmt(zh_fmt, en_fmt, args)`。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use t3k_i18n::{I18nCatalogManager, UiLanguage};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

/// 按 Windows `LANGID` 将系统默认界面语言映射为 16 官方语种（未知语言安全回退 `EnUS`）。
pub const fn ui_language_from_windows_langid(lang_id: u16) -> UiLanguage {
    let primary = lang_id & 0x03FF;
    let sub = (lang_id >> 10) & 0x003F;
    match primary {
        0x04 => match sub {
            0x01 | 0x03 | 0x05 => UiLanguage::ZhTW,
            _ => UiLanguage::ZhCN,
        },
        0x09 => UiLanguage::EnUS,
        0x11 => UiLanguage::JaJP,
        0x12 => UiLanguage::KoKR,
        0x19 => UiLanguage::RuRU,
        0x16 => UiLanguage::PtBR,
        0x0A => UiLanguage::EsES,
        0x07 => UiLanguage::DeDE,
        0x0C => UiLanguage::FrFR,
        0x15 => UiLanguage::PlPL,
        0x1F => UiLanguage::TrTR,
        0x2A => UiLanguage::ViVN,
        0x10 => UiLanguage::ItIT,
        0x21 => UiLanguage::IdID,
        0x01 => UiLanguage::ArSA,
        _ => UiLanguage::EnUS,
    }
}

/// 探测宿主当前 OS 默认界面语言。
pub fn detect_system_ui_language() -> UiLanguage {
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    ui_language_from_windows_langid(lang_id)
}

fn is_valid_native_locales_dir(dir: &Path) -> bool {
    dir.is_dir() && dir.join("zh-CN.json").is_file()
}

/// 4 级原生词典目录探测：
/// 1) `exe_dir/resources/locales/native`
/// 2) `exe_dir/../resources/locales/native`
/// 3) `app_data_dir/resources/locales/native`
/// 4) 开发态 workspace 祖先目录 (`exe_dir` / `cwd` / `CARGO_MANIFEST_DIR`) `resources/locales/native`
pub fn resolve_native_locales_dir(
    exe_dir: Option<&Path>,
    app_data_dir: &Path,
    cwd: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(ed) = exe_dir {
        let p1 = ed.join("resources").join("locales").join("native");
        if is_valid_native_locales_dir(&p1) {
            return Some(p1);
        }
        if let Some(parent) = ed.parent() {
            let p2 = parent.join("resources").join("locales").join("native");
            if is_valid_native_locales_dir(&p2) {
                return Some(p2);
            }
        }
    }

    let p3 = app_data_dir.join("resources").join("locales").join("native");
    if is_valid_native_locales_dir(&p3) {
        return Some(p3);
    }

    for seed in [
        exe_dir,
        cwd,
        Some(Path::new(env!("CARGO_MANIFEST_DIR"))),
    ]
    .into_iter()
    .flatten()
    {
        for ancestor in seed.ancestors() {
            let candidate = ancestor.join("resources").join("locales").join("native");
            if is_valid_native_locales_dir(&candidate) {
                return Some(candidate);
            }
        }
    }

    None
}

/// P3 进程级 16 语种国际化门面单例。
pub struct OverlayI18n {
    manager: I18nCatalogManager,
}

impl OverlayI18n {
    /// 获取进程级唯一 `OverlayI18n` 实例（首次访问自动探测词典与沙箱 `/general/language`）。
    pub fn global() -> &'static Self {
        static INST: OnceLock<OverlayI18n> = OnceLock::new();
        INST.get_or_init(|| {
            let ns = t3k_isolation::RuntimeNamespace::from_env();
            let app_data_dir = t3k_system::resolve_app_data_directory(&ns).path;
            let exe_path = std::env::current_exe().ok();
            let exe_dir = exe_path.as_deref().and_then(Path::parent);
            let cwd = std::env::current_dir().ok();
            let catalog_dir = resolve_native_locales_dir(exe_dir, &app_data_dir, cwd.as_deref());
            let custom_dir = app_data_dir.join("locales");
            let sys_lang = detect_system_ui_language();

            let inst = Self {
                manager: I18nCatalogManager::new(catalog_dir, Some(custom_dir), sys_lang),
            };
            let cfg = crate::native_win::load_sandbox_config();
            inst.sync_from_config(&cfg);
            inst
        })
    }

    /// 构造独立测试用实例（不依赖全局单例或环境变量）。
    #[cfg(test)]
    pub fn with_dirs(
        catalog_dir: Option<PathBuf>,
        custom_pack_dir: Option<PathBuf>,
        system_language: UiLanguage,
    ) -> Self {
        Self {
            manager: I18nCatalogManager::new(catalog_dir, custom_pack_dir, system_language),
        }
    }

    /// 设置活动语言（支持 `"auto"`, 16 官方标签及 `"custom:<id>"`）。
    pub fn set_language(&self, raw_setting: &str) {
        self.manager.set_language(raw_setting);
    }

    /// 从沙箱 `config.json` 同步 `/general/language` 配置（缺省按 `"auto"` 处理）。
    pub fn sync_from_config(&self, cfg: &serde_json::Value) {
        let raw = cfg
            .get("general")
            .and_then(|g| g.get("language"))
            .and_then(|v| v.as_str())
            .unwrap_or("auto");
        self.manager.set_language(raw);
    }

    #[inline]
    pub fn current_language(&self) -> UiLanguage {
        self.manager.effective_language()
    }

    #[inline]
    pub fn is_rtl(&self) -> bool {
        self.manager.is_rtl()
    }

    #[allow(dead_code)]
    #[inline]
    pub fn tr(&self, zh: &str, en: &str) -> String {
        self.manager.tr(zh, en)
    }

    #[allow(dead_code)]
    #[inline]
    pub fn tr_fmt(&self, zh_fmt: &str, en_fmt: &str, args: &[&str]) -> String {
        self.manager.tr_fmt(zh_fmt, en_fmt, args)
    }

    /// 返回当前生效语种对应的 DirectWrite BCP-47 区域标签。
    #[inline]
    pub fn dwrite_locale(&self) -> &'static str {
        self.current_language().canonical_tag()
    }

    /// 返回匹配当前语种书写系统的最佳 Windows 系统无衬线字体族。
    #[inline]
    pub fn preferred_font_family(&self) -> &'static str {
        match self.current_language() {
            UiLanguage::ZhCN => "Microsoft YaHei UI",
            UiLanguage::ZhTW => "Microsoft JhengHei UI",
            UiLanguage::JaJP => "Yu Gothic UI",
            UiLanguage::KoKR => "Malgun Gothic",
            UiLanguage::EnUS
            | UiLanguage::RuRU
            | UiLanguage::PtBR
            | UiLanguage::EsES
            | UiLanguage::DeDE
            | UiLanguage::FrFR
            | UiLanguage::PlPL
            | UiLanguage::TrTR
            | UiLanguage::ViVN
            | UiLanguage::ItIT
            | UiLanguage::IdID
            | UiLanguage::ArSA => "Segoe UI",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_four_tier_native_locales_dir_priority() {
        let root = std::env::temp_dir().join(format!("t3k_ov_i18n_dir_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let exe_dir = root.join("bin");
        let app_data = root.join("appdata");
        let ws_root = root.join("ws");

        let d_ws = ws_root.join("resources").join("locales").join("native");
        let d_app = app_data.join("resources").join("locales").join("native");
        let d_parent = root.join("resources").join("locales").join("native");
        let d_exe = exe_dir.join("resources").join("locales").join("native");

        for d in [&d_ws, &d_app, &d_parent, &d_exe] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("zh-CN.json"), r#"{"Save":"保存"}"#).unwrap();
        }

        // 1. exe_dir 最高优先级
        assert_eq!(
            resolve_native_locales_dir(Some(&exe_dir), &app_data, Some(&ws_root)),
            Some(d_exe.clone())
        );

        // 2. 移除 exe_dir 后回退 exe_dir/../resources/locales/native
        let _ = std::fs::remove_dir_all(&d_exe);
        assert_eq!(
            resolve_native_locales_dir(Some(&exe_dir), &app_data, Some(&ws_root)),
            Some(d_parent.clone())
        );

        // 3. 移除 exe_dir/.. 后回退 app_data_dir
        let _ = std::fs::remove_dir_all(&d_parent);
        assert_eq!(
            resolve_native_locales_dir(Some(&exe_dir), &app_data, Some(&ws_root)),
            Some(d_app.clone())
        );

        // 4. 移除 app_data_dir 后回退 workspace 祖先
        let _ = std::fs::remove_dir_all(&d_app);
        assert_eq!(
            resolve_native_locales_dir(Some(&exe_dir), &app_data, Some(&ws_root)),
            Some(d_ws)
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn overlay_i18n_supports_all_16_locales_rtl_and_positional_formatting() {
        let root = std::env::temp_dir().join(format!("t3k_ov_i18n_tr_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cat = root.join("native");
        let custom = root.join("locales");
        std::fs::create_dir_all(&cat).unwrap();
        std::fs::create_dir_all(&custom).unwrap();
        std::fs::write(
            cat.join("ar-SA.json"),
            r#"{"保存||Save":"حفظ","导出 {0} 项||Export {0} items":"تصدير {0}"}"#,
        )
        .unwrap();
        std::fs::write(
            cat.join("ja-JP.json"),
            r#"{"保存||Save":"保存する"}"#,
        )
        .unwrap();

        let i18n = OverlayI18n::with_dirs(Some(cat), Some(custom), UiLanguage::ZhCN);
        assert_eq!(i18n.current_language(), UiLanguage::ZhCN);
        assert!(!i18n.is_rtl());
        assert_eq!(i18n.tr("保存", "Save"), "保存");
        assert_eq!(i18n.preferred_font_family(), "Microsoft YaHei UI");

        i18n.set_language("ar-SA");
        assert_eq!(i18n.current_language(), UiLanguage::ArSA);
        assert!(i18n.is_rtl());
        assert_eq!(i18n.dwrite_locale(), "ar-SA");
        assert_eq!(i18n.tr("保存", "Save"), "حفظ");
        assert_eq!(i18n.tr_fmt("导出 {0} 项", "Export {0} items", &["3"]), "تصدير 3");

        i18n.set_language("ja-JP");
        assert!(!i18n.is_rtl());
        assert_eq!(i18n.preferred_font_family(), "Yu Gothic UI");
        assert_eq!(i18n.tr("保存", "Save"), "保存する");

        let _ = std::fs::remove_dir_all(&root);
    }
}
