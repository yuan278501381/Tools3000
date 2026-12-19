// ─────────────────────────────────────────────────────────────────────────────
// i18n.rs — GPUI 0.3 全栈 16 语种、自定义语言包热覆盖与世界级 RTL 逻辑布局中枢
//
// 架构准则（对标 WinUI 3 / Fluent UI / VS Code / Figma / Apple HIG）：
//   1. 单一事实源：100% 驱动自 i18n/locales/*.json（编译期零 I/O 排序二分查找）
//      + 运行期 .t3klang.json 自定义/覆盖包热注入，4 级查表优先级：
//      custom_overrides -> builtin[resolved_code] -> builtin["en"] -> fallback；
//   2. 零文字重叠：按语种自动提供清晰字族栈与音标安全行高系数，配合组件层 min_w_0 / flex_wrap；
//   3. 逻辑 RTL 镜像（阿拉伯语 ar 等）：
//      - 绝不对 HWND 施加 WS_EX_LAYOUTRTL 翻转 Direct2D 像素，而是在 Flexbox 逻辑层
//        使用 RtlLayoutExt（h_dir / flex_row_dir / items_start_dir / text_start_dir / border_start_1）
//        实现全 7 窗无失真镜像；
//      - 方向性图标语义分治（Chevron/Arrow 自动镜像；Check/Close/Clock/Media 保持不镜像）；
//      - 技术令牌（路径、快捷键 Ctrl+Shift+A、版本号 v1.7.0、URL、代码）强制 UAX #9 LRI..PDI 隔离。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{BTreeMap, HashMap};
#[cfg(not(test))]
use std::sync::{OnceLock, RwLock};

use gpui_kit::{Div, SharedString, Styled, TextAlign};
use tools3000_design_tokens::{is_rtl_locale, resolve_locale_with_hint};
use tools3000_settings_model::i18n::{
    format_interpolated, lookup_builtin, lookup_key_by_zh, wrap_bidi_ltr_isolate, SettingsI18n,
};

#[derive(Debug, Clone)]
pub struct LocaleRuntime {
    pub configured_tag: String,
    pub resolved_code: String,
    pub is_rtl: bool,
    pub active_custom_pack_id: String,
    pub custom_overrides: HashMap<String, String>,
    pub epoch: u64,
}

impl Default for LocaleRuntime {
    fn default() -> Self {
        #[cfg(test)]
        let resolved = "zh";
        #[cfg(not(test))]
        let resolved = resolve_locale_with_hint("auto", None);
        Self {
            configured_tag: "auto".to_string(),
            resolved_code: resolved.to_string(),
            is_rtl: is_rtl_locale(resolved),
            active_custom_pack_id: String::new(),
            custom_overrides: HashMap::new(),
            epoch: 1,
        }
    }
}

#[cfg(not(test))]
static LOCALE_RUNTIME: OnceLock<RwLock<LocaleRuntime>> = OnceLock::new();

#[cfg(test)]
std::thread_local! {
    static TEST_THREAD_LOCALE: std::cell::RefCell<LocaleRuntime> = std::cell::RefCell::new(LocaleRuntime::default());
}

fn with_runtime_read<R>(f: impl FnOnce(&LocaleRuntime) -> R) -> R {
    #[cfg(test)]
    {
        TEST_THREAD_LOCALE.with(|cell| f(&cell.borrow()))
    }
    #[cfg(not(test))]
    {
        let lock = LOCALE_RUNTIME.get_or_init(|| RwLock::new(LocaleRuntime::default()));
        match lock.read() {
            Ok(guard) => f(&guard),
            Err(poisoned) => f(&poisoned.into_inner()),
        }
    }
}

fn with_runtime_write<R>(f: impl FnOnce(&mut LocaleRuntime) -> R) -> R {
    #[cfg(test)]
    {
        TEST_THREAD_LOCALE.with(|cell| f(&mut cell.borrow_mut()))
    }
    #[cfg(not(test))]
    {
        let lock = LOCALE_RUNTIME.get_or_init(|| RwLock::new(LocaleRuntime::default()));
        match lock.write() {
            Ok(mut guard) => f(&mut guard),
            Err(poisoned) => f(&mut poisoned.into_inner()),
        }
    }
}

/// 更新进程级活跃语种、RTL 状态及自定义语言包覆盖表；返回是否发生实质变更。
pub fn set_locale_state(
    configured_tag: &str,
    resolved_hint: Option<&str>,
    rtl_override: Option<bool>,
    active_custom_pack_id: Option<&str>,
    custom_overrides: Option<HashMap<String, String>>,
) -> bool {
    let trimmed_cfg = configured_tag.trim();
    let effective_cfg = if trimmed_cfg.is_empty() { "auto" } else { trimmed_cfg };
    let resolved = resolve_locale_with_hint(effective_cfg, resolved_hint);
    let next_rtl = rtl_override.unwrap_or_else(|| is_rtl_locale(resolved));

    with_runtime_write(|rt| {
        let mut changed = false;
        if rt.configured_tag != effective_cfg {
            rt.configured_tag = effective_cfg.to_string();
            changed = true;
        }
        if rt.resolved_code != resolved {
            rt.resolved_code = resolved.to_string();
            changed = true;
        }
        if rt.is_rtl != next_rtl {
            rt.is_rtl = next_rtl;
            changed = true;
        }
        if let Some(pack_id) = active_custom_pack_id {
            let trimmed_id = pack_id.trim();
            if rt.active_custom_pack_id != trimmed_id {
                rt.active_custom_pack_id = trimmed_id.to_string();
                changed = true;
            }
        }
        if let Some(overrides) = custom_overrides {
            if rt.custom_overrides != overrides {
                rt.custom_overrides = overrides;
                changed = true;
            }
        }
        if changed {
            rt.epoch = rt.epoch.wrapping_add(1);
        }
        changed
    })
}

/// 仅更新自定义语言包 UI 覆盖表与可选 RTL 覆盖（供异步 `i18n.getCustomPackPayload` 回调调用）
pub fn apply_custom_overrides(
    active_pack_id: &str,
    rtl_override: Option<bool>,
    overrides: HashMap<String, String>,
) -> bool {
    with_runtime_write(|rt| {
        let mut changed = false;
        if rt.active_custom_pack_id != active_pack_id {
            rt.active_custom_pack_id = active_pack_id.to_string();
            changed = true;
        }
        let target_rtl = rtl_override.unwrap_or_else(|| is_rtl_locale(&rt.resolved_code));
        if rt.is_rtl != target_rtl {
            rt.is_rtl = target_rtl;
            changed = true;
        }
        if rt.custom_overrides != overrides {
            rt.custom_overrides = overrides;
            changed = true;
        }
        if changed {
            rt.epoch = rt.epoch.wrapping_add(1);
        }
        changed
    })
}

/// 读取当前解析后的 16 官方语种规范代码（如 `"zh"`, `"en"`, `"de"`, `"ja"`, `"ar"`）
pub fn locale_code() -> String {
    with_runtime_read(|rt| rt.resolved_code.clone())
}

/// 读取当前用户配置的原始语言设置（如 `"auto"`, `"zh-CN"`, `"ar-SA"`, `"custom:my_pack"`）
pub fn configured_tag() -> String {
    with_runtime_read(|rt| rt.configured_tag.clone())
}

/// 当前界面是否处于 RTL（从右向左，如阿拉伯语）布局模式
pub fn is_rtl() -> bool {
    with_runtime_read(|rt| rt.is_rtl)
}

/// 构造当前进程的 `SettingsI18n` 快照（供 `settings_model` 检索与过滤复用）
pub fn current_settings_i18n() -> SettingsI18n {
    with_runtime_read(|rt| SettingsI18n {
        code: rt.resolved_code.clone(),
        rtl: rt.is_rtl,
        custom_overrides: rt.custom_overrides.clone(),
    })
}

/// 按字典键 4 级查表并返回 `SharedString`（`custom_overrides -> active_locale -> en -> key`）
pub fn t(key: &str) -> SharedString {
    t_str(key).into()
}

/// 按字典键 4 级查表并返回 `String`
pub fn t_str(key: &str) -> String {
    if key.is_empty() {
        return String::new();
    }
    with_runtime_read(|rt| {
        if let Some(ov) = rt.custom_overrides.get(key) {
            if !ov.is_empty() {
                return ov.clone();
            }
        }
        let hit = lookup_builtin(&rt.resolved_code, key);
        if !hit.is_empty() {
            return hit.to_string();
        }
        let en = lookup_builtin("en", key);
        if !en.is_empty() {
            return en.to_string();
        }
        key.to_string()
    })
}

/// 按字典键查表并带参数插值（在 RTL 模式下自动对路径/快捷键/数字/拉丁技术令牌施加 LRI..PDI 隔离）
pub fn tf(key: &str, args: &[(&str, &str)]) -> SharedString {
    tf_str(key, args).into()
}

/// 按字典键查表并带参数插值返回 `String`
pub fn tf_str(key: &str, args: &[(&str, &str)]) -> String {
    let (tmpl, rtl) = with_runtime_read(|rt| {
        let raw = if let Some(ov) = rt.custom_overrides.get(key).filter(|s| !s.is_empty()) {
            ov.clone()
        } else {
            let hit = lookup_builtin(&rt.resolved_code, key);
            if !hit.is_empty() {
                hit.to_string()
            } else {
                let en = lookup_builtin("en", key);
                if !en.is_empty() {
                    en.to_string()
                } else {
                    key.to_string()
                }
            }
        };
        (raw, rt.is_rtl)
    });
    format_interpolated(&tmpl, args, rtl)
}

/// 按 key 优先查 16 语种词典，未命中时按当前语种智能回退至中文或英文
pub fn t_or(key: &str, fallback_zh: &str, fallback_en: &str) -> SharedString {
    t_or_str(key, fallback_zh, fallback_en).into()
}

pub fn t_or_str(key: &str, fallback_zh: &str, fallback_en: &str) -> String {
    with_runtime_read(|rt| {
        if !key.is_empty() {
            if let Some(ov) = rt.custom_overrides.get(key) {
                if !ov.is_empty() {
                    return ov.clone();
                }
            }
            let hit = lookup_builtin(&rt.resolved_code, key);
            if !hit.is_empty() {
                return hit.to_string();
            }
            let en = lookup_builtin("en", key);
            if !en.is_empty() {
                return en.to_string();
            }
        }
        if !fallback_zh.is_empty() {
            if let Some(auto_key) = lookup_key_by_zh(fallback_zh) {
                if let Some(ov) = rt.custom_overrides.get(auto_key) {
                    if !ov.is_empty() {
                        return ov.clone();
                    }
                }
                let hit = lookup_builtin(&rt.resolved_code, auto_key);
                if !hit.is_empty() {
                    return hit.to_string();
                }
                let en = lookup_builtin("en", auto_key);
                if !en.is_empty() {
                    return en.to_string();
                }
            }
        }
        if rt.resolved_code == "zh" {
            return fallback_zh.to_string();
        }
        if !fallback_en.is_empty() {
            return fallback_en.to_string();
        }
        fallback_zh.to_string()
    })
}

/// 通过唯一事实源中文原文 O(log N) 反查官方 Key 并输出当前活跃 16 语种/自定义包译文
pub fn tr_zh(zh: &str) -> SharedString {
    tr_zh_str(zh).into()
}

pub fn tr_zh_str(zh: &str) -> String {
    if let Some(key) = lookup_key_by_zh(zh) {
        return t_str(key);
    }
    zh.to_string()
}

/// 通过唯一事实源中文模板（使用 `{{var}}` 命名占位符）反查官方 Key，
/// 输出当前活跃 16 语种/自定义包译文，并在 RTL 模式下自动对路径/快捷键/数字/拉丁技术令牌施加 BiDi 隔离。
pub fn tr_zh_fmt(zh_template: &str, args: &[(&str, &str)]) -> SharedString {
    tr_zh_fmt_str(zh_template, args).into()
}

pub fn tr_zh_fmt_str(zh_template: &str, args: &[(&str, &str)]) -> String {
    let rtl = is_rtl();
    let tmpl = if let Some(key) = lookup_key_by_zh(zh_template) {
        t_str(key)
    } else {
        zh_template.to_string()
    };
    format_interpolated(&tmpl, args, rtl)
}

/// 在 RTL 模式下为路径、快捷键、版本号、进程名、URL 等技术令牌施加 UAX #9 LRI..PDI 隔离
pub fn ltr_isolate(s: &str) -> SharedString {
    if is_rtl() {
        wrap_bidi_ltr_isolate(s).into()
    } else {
        SharedString::from(s.to_string())
    }
}

/// 导出指定基准语种全量 UI 词条（供 `i18n.exportLanguagePack` 生成完整 `.t3klang.json`）
pub fn export_entries_for_base(base_lang: &str) -> BTreeMap<String, String> {
    SettingsI18n::export_entries(base_lang)
}

// ─────────────────────────────────────────────────────────────────────────────
// 世界级 RTL 逻辑布局扩展原语（对标 WinUI 3 / Fluent UI / Figma）
// ─────────────────────────────────────────────────────────────────────────────

/// 创建自动遵循当前 LTR / RTL 方向的水平容器（替代裸 `h_flex()` 用于行/工具栏/导航/卡片头）
pub fn h_dir() -> Div {
    let d = gpui_kit::div().flex();
    if is_rtl() {
        d.flex_row_reverse()
    } else {
        d.flex_row()
    }
}

/// 语义对齐扩展：让任意 GPUI 元素一键适配 LTR/RTL 逻辑首尾与对齐方向
pub trait RtlStyledExt: Styled + Sized {
    /// 将水平流切换为当前语种逻辑方向（LTR=`flex_row`，RTL=`flex_row_reverse`）
    fn flex_row_dir(self) -> Self {
        if is_rtl() {
            self.flex_row_reverse()
        } else {
            self.flex_row()
        }
    }

    /// 逻辑起始交叉轴对齐（列容器内：LTR=`items_start`，RTL=`items_end`）
    fn items_start_dir(self) -> Self {
        if is_rtl() {
            self.items_end()
        } else {
            self.items_start()
        }
    }

    /// 逻辑末端交叉轴对齐（列容器内：LTR=`items_end`，RTL=`items_start`）
    fn items_end_dir(self) -> Self {
        if is_rtl() {
            self.items_start()
        } else {
            self.items_end()
        }
    }

    /// 逻辑起始文本对齐（LTR=`text_left`，RTL=`text_right`）
    fn text_start_dir(self) -> Self {
        if is_rtl() {
            self.text_align(TextAlign::Right)
        } else {
            self.text_align(TextAlign::Left)
        }
    }

    /// 逻辑末端文本对齐（LTR=`text_right`，RTL=`text_left`）
    fn text_end_dir(self) -> Self {
        if is_rtl() {
            self.text_align(TextAlign::Left)
        } else {
            self.text_align(TextAlign::Right)
        }
    }

    /// 逻辑首端 1px 边框（LTR=`border_l_1`，RTL=`border_r_1`）
    fn border_start_1(self) -> Self {
        if is_rtl() {
            self.border_r_1()
        } else {
            self.border_l_1()
        }
    }

    /// 逻辑末端 1px 边框（侧边栏分隔线：LTR=`border_r_1`，RTL=`border_l_1`）
    fn border_end_1(self) -> Self {
        if is_rtl() {
            self.border_l_1()
        } else {
            self.border_r_1()
        }
    }
}

impl<E: Styled + Sized> RtlStyledExt for E {}

/// 方向性图标语义分治（Apple HIG & Fluent RTL 标准）：
/// - 前进/展开箭头（`chevron-right` / `arrow-right`）在 RTL 模式下镜像为向左；
/// - 勾选、关闭、时钟、搜索、播放器进度条绝不镜像。
pub fn icon_chevron_forward() -> &'static str {
    if is_rtl() {
        "chevron-left"
    } else {
        "chevron-right"
    }
}

pub fn icon_chevron_back() -> &'static str {
    if is_rtl() {
        "chevron-right"
    } else {
        "chevron-left"
    }
}

#[cfg(test)]
pub fn icon_arrow_forward() -> &'static str {
    if is_rtl() {
        "arrow-left"
    } else {
        "arrow-right"
    }
}

pub fn icon_arrow_back() -> &'static str {
    if is_rtl() {
        "arrow-right"
    } else {
        "arrow-left"
    }
}

#[cfg(test)]
pub static TEST_LOCALE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_locale_switches_between_16_locales_rtl_and_custom_overrides() {
        let _guard = TEST_LOCALE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_locale_state("en", None, None, Some(""), Some(HashMap::new()));
        assert_eq!(locale_code(), "en");
        assert!(!is_rtl());
        assert_eq!(icon_chevron_forward(), "chevron-right");
        assert_eq!(t_str("common.save"), "Save");

        set_locale_state("ar-SA", None, None, Some(""), Some(HashMap::new()));
        assert_eq!(locale_code(), "ar");
        assert!(is_rtl());
        assert_eq!(icon_chevron_forward(), "chevron-left");
        assert_eq!(icon_arrow_forward(), "arrow-left");
        let iso = ltr_isolate("Ctrl+Shift+A");
        assert!(iso.starts_with('\u{2066}') && iso.ends_with('\u{2069}'));

        let mut ov = HashMap::new();
        ov.insert("common.save".to_string(), "حفظ مخصص".to_string());
        apply_custom_overrides("my_ar_override", Some(true), ov);
        assert_eq!(t_str("common.save"), "حفظ مخصص");

        // 恢复默认
        set_locale_state("zh-CN", None, None, Some(""), Some(HashMap::new()));
        assert_eq!(locale_code(), "zh");
        assert!(!is_rtl());
    }

    #[test]
    fn wm_tabs_and_search_table_translate_without_han_in_english_and_arabic() {
        let _guard = TEST_LOCALE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let has_han = |s: &str| s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
        let samples = [
            "桌面工作区 (Workspaces)",
            "捕获实时工作区",
            "Quick Switch 窗口速切中枢",
            "任意位置拖拽与缩放 (Alt-Drag)",
            "多屏协同与托盘收纳 (Multi-Monitor & Tray)",
            "选择与管理列",
            "自动调整所有列宽（自适应）",
            "WebDAV 地址（如 https://dav.example.com/Tools3000）",
            "按文件名、应用、窗口标题或日期筛选...",
        ];
        for lang in ["en", "ar-SA"] {
            set_locale_state(lang, None, None, Some(""), Some(HashMap::new()));
            for zh in samples {
                let translated = tr_zh_str(zh);
                assert_ne!(translated, zh, "locale {lang} fell back to Chinese for '{zh}'");
                assert!(!has_han(&translated), "locale {lang} leaked Han for '{zh}': '{translated}'");
            }
        }
        set_locale_state("zh-CN", None, None, Some(""), Some(HashMap::new()));
    }
}
