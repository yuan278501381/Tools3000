//! `t3k-i18n` — Tools3000 16 语种单语种按需加载词典与 `.t3klang.json` 自定义语言包校验层。
//!
//! 严格分层红线：本 crate 仅依赖 `t3k-logging` 与 `t3k-system`，严禁反向依赖 `t3k-config`。

pub mod catalog;
pub mod constants;
pub mod custom_pack;

pub use catalog::{
    I18nCatalogManager, UiLanguage, detect_system_ui_language, format_positional,
    is_follow_system_setting, is_rtl_language_tag, normalize_bundle_code,
    normalize_canonical_language_tag, normalize_os_primary_lang_bucket, parse_language_tag,
    resolve_native_locales_dir, resolve_ui_language, resolve_ui_language_with_fallback,
    should_prefer_hinted_cjk_font, try_parse_official_language_tag,
};
pub use custom_pack::{
    CustomLanguagePackMeta, CustomLanguagePackSummary, CustomLanguagePackValidationResult,
    LoadedCustomLanguagePack, extract_custom_pack_id, extract_positional_placeholders,
    extract_printf_placeholders, is_custom_language_setting,
    is_untranslated_identity_native_overlay_entry, is_valid_custom_pack_id,
    list_custom_language_packs, load_custom_pack_from_dir, load_custom_pack_meta_from_file,
    load_custom_pack_native_entries_from_file, load_custom_pack_ui_entries_from_file,
    read_bounded_custom_pack_file, resolve_custom_pack_file_path_in_dir,
    validate_custom_language_pack_bytes, validate_custom_language_pack_json,
};
