// ─────────────────────────────────────────────────────────────────────────────
// settings_system/custom_lang_banner.rs — 自定义语言包覆盖生效显性提示条 (SSOT)
//
// 职责：
//   1. 精准探测 `custom_lang_packs` 中是否存在正在覆盖当前生效官方语种的 `.t3klang.json`；
//   2. 渲染克制高质感的柔和语义提示条（Lucide `info` 矢量图标、零 Unicode Emoji、全 RTL 镜像）；
//   3. 右侧提供一键「恢复官方原版」安全确认入口，经 `i18n.removeCustomPack` 即时移除覆盖并热还原。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 解析自定义语言包操作回包 Toast、错误与激活语种变更（外迁自 general.rs 守住行数上限）
pub(super) fn parse_i18n_action_outcome(res: &Value) -> Option<(String, bool, Option<String>)> {
    let canceled = res
        .get("cancelled")
        .or_else(|| res.get("canceled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if canceled {
        return None;
    }
    let ok = res
        .get("success")
        .or_else(|| res.get("ok"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if ok {
        let msg = res
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| {
                res.get("packs")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        i18n::tr_zh_fmt_str(
                            "已重载 {{count}} 个自定义语言包",
                            &[("count", &format!("{}", arr.len()))],
                        )
                    })
            })
            .or_else(|| {
                res.get("filePath")
                    .or_else(|| res.get("path"))
                    .or_else(|| res.get("selectedPath"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|p| i18n::tr_zh_fmt_str("语言包操作完成：{{p}}", &[("p", p)]))
            })
            .unwrap_or_else(|| i18n::tr_zh_str("自定义语言包操作已完成"));
        let active_locale = res
            .get("activeLocale")
            .or_else(|| res.get("activatedLocale"))
            .or_else(|| res.get("fallbackLocale"))
            .or_else(|| res.get("language"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        Some((msg, false, active_locale))
    } else {
        let err_list = res
            .get("errors")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("；")
            })
            .filter(|s| !s.is_empty());
        let err_raw = err_list
            .or_else(|| {
                res.get("errorMessage")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
            })
            .or_else(|| {
                res.get("error").and_then(|e| {
                    e.as_str()
                        .or_else(|| e.get("message").and_then(Value::as_str))
                        .or_else(|| e.get("code").and_then(Value::as_str))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                })
            })
            .or_else(|| {
                res.get("errorCode")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
            });
        let msg = err_raw
            .map(|raw| crate::ipc_errors::friendly_backend_error(&raw))
            .unwrap_or_else(|| i18n::tr_zh_str("语言包操作失败"));
        Some((msg, true, None))
    }
}

/// 当前正在覆写官方语言的活跃自定义语言包摘要
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views::settings_view) struct ActiveCustomLangOverrideInfo {
    pub id: String,
    pub official_tag: String,
    pub display_name: String,
    pub file_name: String,
}

/// 将任意官方语言标签/简写归一化为规范 BCP-47 标识（与 C++ `UiI18n::tryParseOfficialLanguageTag` 对齐）
pub(crate) fn normalize_official_locale_tag(raw: &str) -> Option<&'static str> {
    let lower = raw.trim().replace('_', "-").to_ascii_lowercase();
    match lower.as_str() {
        "zh" | "zh-cn" | "zh-sg" | "zh-hans" => Some("zh-CN"),
        "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" => Some("zh-TW"),
        "en" | "en-us" | "en-gb" => Some("en-US"),
        "ja" | "ja-jp" => Some("ja-JP"),
        "ko" | "ko-kr" => Some("ko-KR"),
        "ru" | "ru-ru" => Some("ru-RU"),
        "pt" | "pt-br" | "pt-pt" => Some("pt-BR"),
        "es" | "es-es" | "es-419" | "es-mx" => Some("es-ES"),
        "de" | "de-de" | "de-at" | "de-ch" => Some("de-DE"),
        "fr" | "fr-fr" | "fr-ca" | "fr-be" | "fr-ch" => Some("fr-FR"),
        "pl" | "pl-pl" => Some("pl-PL"),
        "tr" | "tr-tr" => Some("tr-TR"),
        "vi" | "vi-vn" => Some("vi-VN"),
        "it" | "it-it" | "it-ch" => Some("it-IT"),
        "id" | "id-id" | "in" | "in-id" => Some("id-ID"),
        "ar" | "ar-sa" | "ar-eg" | "ar-ae" => Some("ar-SA"),
        _ => None,
    }
}

/// 从 `custom_lang_packs` 列表中查找当前正在覆写官方语言的活跃自定义包（纯函数，便于单测验证）
pub(in crate::views::settings_view) fn find_active_official_override_pack(
    packs: &[Value],
    effective_lang_hint: &str,
) -> Option<ActiveCustomLangOverrideInfo> {
    let effective_canonical = normalize_official_locale_tag(effective_lang_hint);

    for pack in packs {
        let is_official_override = pack
            .get("isOfficialOverride")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !is_official_override {
            continue;
        }

        let id = pack
            .get("id")
            .or_else(|| pack.get("code"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            continue;
        }

        let official_tag = pack
            .get("officialTag")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| id.clone());

        // 优先信任后端 `active` 布尔真值；仅在离线/缺省字段时按当前生效规范语种兜底匹配
        let is_active = match pack.get("active").and_then(Value::as_bool) {
            Some(flag) => flag,
            None => {
                let pack_canonical = normalize_official_locale_tag(&official_tag)
                    .or_else(|| normalize_official_locale_tag(&id));
                match (pack_canonical, effective_canonical) {
                    (Some(a), Some(b)) => a == b,
                    _ => {
                        !effective_lang_hint.trim().is_empty()
                            && (official_tag.eq_ignore_ascii_case(effective_lang_hint.trim())
                                || id.eq_ignore_ascii_case(effective_lang_hint.trim()))
                    }
                }
            }
        };
        if !is_active {
            continue;
        }

        let display_name = pack
            .get("nativeName")
            .or_else(|| pack.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| id.clone());

        let file_name = pack
            .get("fileName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{official_tag}.t3klang.json"));

        return Some(ActiveCustomLangOverrideInfo {
            id,
            official_tag,
            display_name,
            file_name,
        });
    }
    None
}

impl SettingsAppView {
    /// 检测当前生效官方语言是否正被本地 `.t3klang.json` 自定义包覆盖；
    /// 若生效则渲染柔和语义提示条与一键「恢复官方原版」操作入口。
    pub(in crate::views::settings_view) fn render_active_custom_lang_override_notice(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let effective_hint = self
            .domains
            .get("general")
            .and_then(|g| g.get("resolvedLanguage").or_else(|| g.get("language")))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.lang);

        let info = find_active_official_override_pack(&self.custom_lang_packs, effective_hint)?;

        let title = i18n::tr_zh_fmt_str(
            "当前界面正由自定义语言包覆盖（{{name}}）",
            &[("name", info.display_name.as_str())],
        );
        let isolated_file = ltr_isolate(&info.file_name).to_string();
        let subtitle = i18n::tr_zh_fmt_str(
            "已从本地文件 {{file}} 载入覆写词条；若需恢复内置原版译文，可一键移除该覆盖包。",
            &[("file", isolated_file.as_str())],
        );

        let pack_id = info.id.clone();
        let pack_name = info.display_name.clone();
        let pack_file = isolated_file;

        let banner = h_dir()
            .id("gen-custom-lang-override-notice")
            .w_full()
            .px(px(14.0))
            .py(px(11.0))
            .rounded(px(R_CARD))
            .bg(pal.accent_soft)
            .border_1()
            .border_color(pal.accent_border)
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(12.0))
            .child(
                h_dir()
                    .flex_1()
                    .min_w(px(220.0))
                    .items_start()
                    .gap(px(10.0))
                    .child(
                        div()
                            .mt(px(1.5))
                            .flex_shrink_0()
                            .child(lucide_svg("info", 15.5).text_color(pal.accent_text)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(3.0))
                            .child(
                                h_dir()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(7.0))
                                    .child(
                                        div()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_BODY,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(title),
                                    )
                                    .child(status_pill(
                                        pal.accent,
                                        i18n::tr_zh_str("自定义语言包覆盖生效中"),
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(subtitle),
                            ),
                    ),
            )
            .child(
                std_button(
                    "gen-custom-lang-restore-official",
                    i18n::tr_zh_str("恢复官方原版"),
                    BTN_H_COMPACT,
                )
                .outline()
                .flex_shrink_0()
                .icon(t3k_btn_icon("rotate-ccw"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_confirm_modal(
                        i18n::tr_zh_str("恢复官方原版"),
                        i18n::tr_zh_fmt_str(
                            "确定要移除自定义覆盖语言包「{{name}} ({{file}})」并立即恢复内置官方译文吗？",
                            &[
                                ("name", pack_name.as_str()),
                                ("file", pack_file.as_str()),
                            ],
                        ),
                        i18n::tr_zh_str("恢复官方原版"),
                        true,
                        "i18n.removeCustomPack",
                        json!({ "id": pack_id }),
                        i18n::tr_zh_str("已移除覆盖语言包并恢复官方原版译文"),
                        "general",
                        cx,
                    );
                })),
            );

        Some(banner.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_active_official_override_pack() {
        let packs = vec![json!({
            "id": "zh-CN",
            "name": "Chinese (Simplified)",
            "nativeName": "简体中文（精校）",
            "fileName": "zh-CN.t3klang.json",
            "isOfficialOverride": true,
            "officialTag": "zh-CN",
            "active": true
        })];

        let found = find_active_official_override_pack(&packs, "zh-CN")
            .expect("should detect active official override");
        assert_eq!(found.id, "zh-CN");
        assert_eq!(found.official_tag, "zh-CN");
        assert_eq!(found.display_name, "简体中文（精校）");
        assert_eq!(found.file_name, "zh-CN.t3klang.json");
    }

    #[test]
    fn ignores_inactive_official_override_and_custom_extension_packs() {
        let packs = vec![
            json!({
                "id": "zh-CN",
                "nativeName": "简体中文",
                "isOfficialOverride": true,
                "officialTag": "zh-CN",
                "active": false
            }),
            json!({
                "id": "uk-UA",
                "nativeName": "Українська",
                "isOfficialOverride": false,
                "officialTag": "",
                "active": true
            }),
        ];

        assert!(find_active_official_override_pack(&packs, "en-US").is_none());
        assert!(find_active_official_override_pack(&packs, "zh-CN").is_none());
    }

    #[test]
    fn falls_back_to_canonical_locale_match_when_active_field_omitted() {
        let packs = vec![json!({
            "id": "zh-CN",
            "nativeName": "简体中文",
            "isOfficialOverride": true,
            "officialTag": "zh-CN"
        })];

        let matched = find_active_official_override_pack(&packs, "zh")
            .expect("zh should normalize to zh-CN");
        assert_eq!(matched.id, "zh-CN");
        assert_eq!(matched.file_name, "zh-CN.t3klang.json");

        assert!(find_active_official_override_pack(&packs, "en").is_none());
    }
}
