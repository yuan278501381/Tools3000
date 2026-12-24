// ─────────────────────────────────────────────────────────────────────────────
// settings_control/search_syntax.rs — 全局搜索语法与正则表达式速查手册页签
//
// 职责：
//   渲染 3 大速查表（逻辑运算符与路径通配 / 17 项过滤器与内置指令 / 正则速查）及一键复制示例。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ui_primitives::collapsible_section_card;
use tools3000_settings_model::SettingsViewMode;

impl SettingsAppView {
    pub(super) fn render_search_syntax_tab(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // 表 1：运算符与组合（7 条）
        let ops_rows: [(String, &'static str, String); 7] = [
            (i18n::tr_zh_str("空格 (AND)"), "report 2026", i18n::tr_zh_str("同时匹配多个词项（默认逻辑与）")),
            ("| / OR".to_string(), "ext:jpg | ext:png", i18n::tr_zh_str("逻辑或，满足任意一个条件即命中")),
            ("! / NOT".to_string(), "report !draft", i18n::tr_zh_str("逻辑非，排除包含指定词项的文件")),
            ("\" \"".to_string(), "\"Program Files\"", i18n::tr_zh_str("英文双引号精确匹配含空格的完整短语")),
            ("*".to_string(), "*.tsx / *2026*.pdf", i18n::tr_zh_str("通配任意长度的零个或多个字符")),
            ("?".to_string(), "log_202?.txt", i18n::tr_zh_str("通配单个任意字符")),
            ("\\ / /".to_string(), "gzml\\user", i18n::tr_zh_str("跨目录路径通配，原生支持中文拼音与正反斜杠")),
        ];
        // 表 2：过滤器与修饰符（覆盖全部 17 项核心过滤器与修饰符）
        let filter_rows: [(String, &'static str, String); 17] = [
            ("ext:".to_string(), "ext:pdf;docx;xlsx", i18n::tr_zh_str("按一个或多个扩展名精确过滤（分号分隔）")),
            ("file:".to_string(), "file: README", i18n::tr_zh_str("仅匹配文件，排除所有文件夹")),
            ("folder: / dir:".to_string(), "folder: build", i18n::tr_zh_str("仅匹配文件夹目录，排除普通文件")),
            ("path:".to_string(), "path:windows\\system32", i18n::tr_zh_str("在完整父路径 + 文件名中匹配关键词")),
            ("parent: / p:".to_string(), "parent:src\\views", i18n::tr_zh_str("限定直接父目录路径匹配（支持拼音缩写）")),
            ("c:\\ / d:\\".to_string(), "d:\\projects\\ *.rs", i18n::tr_zh_str("限定在指定磁盘盘符或目录下检索")),
            ("exact:".to_string(), "exact:Cargo.toml", i18n::tr_zh_str("严格完整文件名匹配，禁止子串模糊命中")),
            ("content:".to_string(), "content:SELECT", i18n::tr_zh_str("穿透检索文档、代码、PDF、Office 与图纸正文")),
            ("case: / cs:".to_string(), "case:Tools3000", i18n::tr_zh_str("严格区分英文字母大小写匹配")),
            ("pinyin: / py:".to_string(), "pinyin:jh", i18n::tr_zh_str("显式开启中文全拼与拼音首字母检索")),
            ("nopy:".to_string(), "nopy:wd", i18n::tr_zh_str("禁用本词项拼音匹配，仅按原始英文字母匹配")),
            ("b: / bm:".to_string(), "b:github", i18n::tr_zh_str("离线检索 Edge / Chrome / Brave 浏览器书签")),
            ("app:".to_string(), "app:code", i18n::tr_zh_str("离线速搜已安装应用与便携软件（不唤醒 MFT 服务）")),
            ("cmd:".to_string(), "cmd:services", i18n::tr_zh_str("直达 35+ Windows 系统内置命令（如 env/hosts/taskmgr）")),
            ("set:".to_string(), "set:display", i18n::tr_zh_str("直达 85+ Windows 系统设置项（如 wifi/proxy/bluetooth）")),
            ("size:".to_string(), "size:>10mb / size:1mb..50mb", i18n::tr_zh_str("按文件大小筛选（支持 kb/mb/gb 与 > < .. 区间）")),
            ("dm:".to_string(), "dm:today / dm:thisweek", i18n::tr_zh_str("按修改日期筛选（today/yesterday/thisweek/YYYY-MM）")),
        ];
        // 表 3：正则表达式速查手册（10 条，搭配 regex: 使用）
        let regex_rows: [(String, &'static str, String); 10] = [
            ("a|b".to_string(), "regex:foo|bar", i18n::tr_zh_str("匹配 a 或 b 任意分支")),
            (".".to_string(), "regex:v1.0", i18n::tr_zh_str("匹配除换行符外的任意单个字符")),
            ("[abc]".to_string(), "regex:img_[123]", i18n::tr_zh_str("匹配方括号集合内任意单个字符")),
            ("[^abc]".to_string(), "regex:^[^_]\\w+", i18n::tr_zh_str("否定字符集，匹配不在集合内的任意字符")),
            ("[a-z] / [0-9]".to_string(), "regex:[0-9]{4}", i18n::tr_zh_str("字符范围匹配小写字母或数字")),
            ("^".to_string(), "regex:^IMG_", i18n::tr_zh_str("锚定文件名起始位置")),
            ("$".to_string(), "regex:\\.bak$", i18n::tr_zh_str("锚定文件名结束位置")),
            ("* / + / ?".to_string(), "regex:app_\\d+\\.log", i18n::tr_zh_str("量词重复：0+ 次 (*) / 1+ 次 (+) / 0 或 1 次 (?)")),
            ("{n} / {n,m}".to_string(), "regex:\\d{4,8}", i18n::tr_zh_str("精确重复 n 次，或重复 n 至 m 次")),
            ("\\".to_string(), "regex:v1\\.2\\.0", i18n::tr_zh_str("转义正则特殊元字符（如 \\. 匹配真实小数点）")),
        ];

        let is_adv = matches!(self.view_mode, SettingsViewMode::Advanced);
        let ops_exp = self.ui_flags.get("srch_syn_exp_ops").copied().unwrap_or(true);
        let flt_exp = self.ui_flags.get("srch_syn_exp_flt").copied().unwrap_or(is_adv);
        let rgx_exp = self.ui_flags.get("srch_syn_exp_rgx").copied().unwrap_or(is_adv);

        let render_syntax_table = |id_pfx: &'static str,
                                   flag_key: &'static str,
                                   icon_name: &'static str,
                                   title: String,
                                   subtitle: String,
                                   expanded: bool,
                                   rows: &[(String, &'static str, String)],
                                   cx: &mut Context<Self>| {
            let count_badge = SharedString::from(i18n::tr_zh_fmt_str(
                "{{count}} 条",
                &[("count", &rows.len().to_string())],
            ));
            let body: Option<AnyElement> = if expanded {
                Some(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .children(rows.iter().enumerate().map(|(i, (syn, example, desc))| {
                            let ex_cp = (*example).to_string();
                            h_dir()
                                .w_full()
                                .px(px(16.0))
                                .py(px(9.0))
                                .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(kbd_cap(syn.as_str(), pal))
                                        .child(micro_tag(ltr_isolate(example).to_string(), true, pal)),
                                )
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .justify_end()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_end_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(desc.clone()),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("srch-syn-cp-{id_pfx}-{i}")),
                                                "copy",
                                                i18n::tr_zh_str("复制示例语法"),
                                                24.0,
                                            )
                                            .flex_shrink_0()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.copyText",
                                                    json!({ "text": ex_cp }),
                                                    i18n::tr_zh_fmt_str("已复制搜索示例：{{value}}", &[("value", &ex_cp)]),
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                        }))
                        .into_any_element(),
                )
            } else {
                None
            };
            collapsible_section_card(
                SharedString::from(format!("srch-syn-sec-{id_pfx}")),
                icon_name,
                title,
                Some(SharedString::from(subtitle)),
                Some(count_badge),
                expanded,
                pal,
                cx.listener(move |this, _, _, cx| {
                    this.ui_flags.insert(flag_key.to_string(), !expanded);
                    cx.notify();
                }),
                body,
            )
        };

        v_flex()
            .gap(px(14.0))
            .child(render_syntax_table(
                "ops",
                "srch_syn_exp_ops",
                "search",
                i18n::tr_zh_str("表 1 · 逻辑运算符与路径通配符"),
                i18n::tr_zh_str("自由组合与、或、非、精确短语与跨目录拼音通配"),
                ops_exp,
                &ops_rows,
                cx,
            ))
            .child(render_syntax_table(
                "flt",
                "srch_syn_exp_flt",
                "sliders-horizontal",
                i18n::tr_zh_str("表 2 · 专业过滤器、作用域与内置指令前缀"),
                i18n::tr_zh_str("支持扩展名、类型、路径、全文穿透、大小写、拼音、书签、应用/系统指令、体积与修改日期"),
                flt_exp,
                &filter_rows,
                cx,
            ))
            .child(render_syntax_table(
                "rgx",
                "srch_syn_exp_rgx",
                "code",
                i18n::tr_zh_str("表 3 · 正则表达式速查手册 (搭配 regex: 前缀)"),
                i18n::tr_zh_str("在搜索框中输入 regex:<模式> 即可使用完整正则语法精准定位文件"),
                rgx_exp,
                &regex_rows,
                cx,
            ))
            .into_any_element()
    }
}
