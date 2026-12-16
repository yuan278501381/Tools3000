// ─────────────────────────────────────────────────────────────────────────────
// settings_pages_system.rs — 7 大系统与洞察专属工作台（全量旗舰重铸版）
//
// 覆盖页面：
//   1. general     — 主题/强调色、全量动态默认文件管理器、自定义语言包管理器、渲染引擎热切、
//                    便携/标准模式与数据目录、三通道云备份（keepCount/密文提示/二次确认恢复）、
//                    可视化 3 槽脱钩隐私心跳透明卡、全局排除应用（批量+窗口拾取）；
//   2. plugins     — 实时搜索、4 大内置业务域 + 动态外部扩展分组、真实 5 态状态机、
//                    权限/元数据抽屉、关联子页直达、QuickLook 4 款真实适配器；
//   3. hotkeys     — 全中文译名、7 域正交分组、7 维可点击健康筛选胶囊、单热键避让应用弹窗、
//                    7 项功能内上下文快捷键独立卡片；
//   4. workflows   — 上下文超级面板直达、5 内置预设 + 自定义动作流新建/启停/运行/删除；
//   5. stats       — 已抽离至独立高内聚模块 views/stats_studio.rs（CNC 3D 机械键盘热力图与趋势工作台）；
//   6. performance — 紧凑实时三列遥测 + 单行硬件画像、主题色自适应双模策略与 4 格阈值微条、
//                    默认折叠的 22 项 6 大层级透明内存治理矩阵；
//   7. about       — 一体化极简品牌与更新主卡（内联完整状态机）、Apple Settings 风格 Inset Grouped
//                    导航清单、默认折叠的 2 列结构化技术栈网格、终章微光落款与本地化版权致谢。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgb, Context, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    default_value, find_setting_by_id, group_hotkey_names, hotkey_supports_app_exclusion,
    normalize_plugin_id, resolve_domain_value, resolve_hotkey_display_name, HotkeyDomainId,
    SettingsViewMode, HOTKEY_DOMAIN_SPECS,
};

use super::{
    fmt_bilingual, format_bytes_human, selectable_chip, std_button, ActiveModal, SettingsAppView,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{
    cached_mono_font_family, detect_system_dark_mode, find_accent_spec, hex_alpha,
    normalize_accent_id, GpuiPalette, ACCENT_PRESETS, MATERIAL_PRESETS,
};
use tools3000_win32_shell::probe_backdrop_capabilities;
use crate::ui_primitives::{
    app_icon_badge, closing_motto_banner, elevated_card, flat_divider, get_cached_process_icon,
    gradient_hero_card, hotkey_exclusion_trigger, hotkey_recorder_slot, inset_nav_row, kbd_cap,
    kbd_combo, HOTKEY_EXCLUSION_RAIL_WIDTH_PX,
    material_preview_swatch, notice_banner, section_heading, segmented_item, segmented_track,
    status_pill, t3k_btn_icon, tools3000_brand_logo_framed, truncated_text_with_tooltip,
    TypographyExt as _, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL,
};
use crate::window_shell::current_working_set_mb;

/// 支持动态多语言 Tooltip 的扁平删除按钮
fn sys_flat_trash_button(
    id: impl Into<ElementId>,
    tip: impl Into<SharedString>,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let tip = tip.into();
    div()
        .id(id)
        .size(px(26.0))
        .flex_shrink_0()
        .rounded(px(R_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(pal.text_muted)
        .hover(move |s| s.bg(pal.wash).text_color(pal.danger))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(lucide_svg("trash-2", 13.5).text_color(pal.text_muted))
}

/// 支持多语言与 RTL 逻辑方向的录制态提示
fn sys_hotkey_recording_prompt(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    h_dir()
        .px(px(4.5))
        .gap(px(6.0))
        .items_center()
        .child(lucide_svg("keyboard", 13.5).flex_shrink_0().text_color(pal.accent_text))
        .child(
            div()
                .text_size(px(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.accent_text)
                .whitespace_nowrap()
                .child(text.into()),
        )
}

/// 支持多语言的未绑定提示
fn sys_hotkey_empty_prompt(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    div()
        .px(px(4.5))
        .text_size(px(crate::typography::TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_muted)
        .whitespace_nowrap()
        .child(text.into())
}

/// 支持多语言与 RTL 镜像箭头的动作流节点流水线
fn sys_pipeline_flow_chips(steps: &[(String, u32)], pal: GpuiPalette) -> Div {
    let mut row = h_dir().gap(px(5.0)).items_center().flex_wrap();
    for (idx, (label, _tint)) in steps.iter().enumerate() {
        if idx > 0 {
            row = row.child(lucide_svg(icon_chevron_forward(), 12.0).text_color(pal.text_muted));
        }
        let is_last = idx + 1 == steps.len();
        row = row.child(
            div()
                .px(px(8.0))
                .py(px(2.5))
                .rounded(px(R_CHIP))
                .bg(if is_last { pal.wash_strong } else { pal.control_track })
                .border_1()
                .border_color(if is_last { pal.border_subtle } else { pal.border_hairline })
                .text_size(px(crate::typography::TYPE_CAPTION))
                .font_weight(if is_last { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .text_color(if is_last { pal.text_primary } else { pal.text_secondary })
                .child(label.clone()),
        );
    }
    row
}

/// 15 个内置功能模块静态目录元信息（与 C++ plugins.getAll 返回合并，离线亦可完整浏览）
struct BuiltinModuleSpec {
    id: &'static str,
    page_id: Option<&'static str>,
    related_pages: &'static [(&'static str, &'static str)],
    domain: &'static str,
    name_zh: &'static str,
    desc_zh: &'static str,
    icon: &'static str,
}

const BUILTIN_MODULES: &[BuiltinModuleSpec] = &[
    // 域 1：效率捕捉与识字
    BuiltinModuleSpec {
        id: "capture",
        page_id: Some("capture"),
        related_pages: &[("history", "截图历史"), ("ocr", "识字与翻译")],
        domain: "capture",
        name_zh: "截图、贴图与录屏",
        desc_zh: "Direct2D 智能窗口吸附截图、多组置顶贴图、离线 OCR 与演播室录屏",
        icon: "camera",
    },
    BuiltinModuleSpec {
        id: "clipboard",
        page_id: Some("clipboard"),
        related_pages: &[],
        domain: "capture",
        name_zh: "历史剪贴板",
        desc_zh: "5000 条持久化剪贴板历史、顺序粘贴队列与隐私密码避让",
        icon: "clipboard-list",
    },
    BuiltinModuleSpec {
        id: "todo",
        page_id: Some("todo"),
        related_pages: &[],
        domain: "capture",
        name_zh: "待办清单 (To Do)",
        desc_zh: "纯原生本地持久化待办应用，支持任务栏独立固定与 Microsoft To Do 无损导入",
        icon: "square-check",
    },
    // 域 2：输入、手势与窗口掌控
    BuiltinModuleSpec {
        id: "gesture",
        page_id: Some("gesture"),
        related_pages: &[("hotcorner", "屏幕触发角")],
        domain: "input",
        name_zh: "鼠标手势与触发角",
        desc_zh: "分应用作用域手势、17 鼠标滚轮摇杆触发器与屏幕四角快捷触发",
        icon: "mouse",
    },
    BuiltinModuleSpec {
        id: "text_expander",
        page_id: Some("text_expander"),
        related_pages: &[],
        domain: "input",
        name_zh: "快捷短语展开",
        desc_zh: "自定义缩写自动展开、15 枚动态宏模板与密码管理器安全避让",
        icon: "text-cursor-input",
    },
    BuiltinModuleSpec {
        id: "window_manager",
        page_id: Some("window_manager"),
        related_pages: &[],
        domain: "input",
        name_zh: "窗口管理 (WindowKit)",
        desc_zh: "SnapZones 磁吸分屏、Workspaces 工作区快照、Quick Switch 切窗与置顶",
        icon: "layout-grid",
    },
    BuiltinModuleSpec {
        id: "keyboard_remapper",
        page_id: Some("keyboard_remapper"),
        related_pages: &[],
        domain: "input",
        name_zh: "键盘映射与超键层",
        desc_zh: "分应用单键/组合键映射与 CapsLock 人体工学导航层",
        icon: "keyboard-remap",
    },
    // 域 3：全盘检索与文件增强
    BuiltinModuleSpec {
        id: "search",
        page_id: Some("search"),
        related_pages: &[],
        domain: "files",
        name_zh: "全局快速搜索",
        desc_zh: "NTFS MFT 全盘检索、正文搜索、拼音匹配与按需启停内存治理",
        icon: "search",
    },
    BuiltinModuleSpec {
        id: "dialog_enhancer",
        page_id: Some("dialog_enhancer"),
        related_pages: &[],
        domain: "files",
        name_zh: "文件对话框助手",
        desc_zh: "打开/保存对话框收藏导航条、内嵌即打即搜与分应用路径记忆",
        icon: "folder-symlink",
    },
    BuiltinModuleSpec {
        id: "file_locksmith",
        page_id: Some("file_locksmith"),
        related_pages: &[],
        domain: "files",
        name_zh: "文件占用解锁",
        desc_zh: "右键菜单快速定位并解除被进程锁定的文件或文件夹",
        icon: "lock-open",
    },
    BuiltinModuleSpec {
        id: "quick_look",
        page_id: None,
        related_pages: &[],
        domain: "files",
        name_zh: "空格快速预览 (QuickLook)",
        desc_zh: "在资源管理器与第三方文件管理器中按空格瞬间预览文档、代码与图像",
        icon: "eye",
    },
    BuiltinModuleSpec {
        id: "picasa_viewer",
        page_id: Some("picasa_viewer"),
        related_pages: &[],
        domain: "files",
        name_zh: "Picasa 极速看图器",
        desc_zh: "经典无边框悬浮看图体验，支持 41 种常见/RAW/HDR 图像格式",
        icon: "image",
    },
    // 域 4：演示呈现与远程护航
    BuiltinModuleSpec {
        id: "keycast",
        page_id: Some("keycast"),
        related_pages: &[],
        domain: "present",
        name_zh: "按键回显 (Keycast)",
        desc_zh: "演示、教学与录屏期间实时渲染机械键帽组合键 HUD",
        icon: "keyboard",
    },
    BuiltinModuleSpec {
        id: "spotlight",
        page_id: Some("spotlight"),
        related_pages: &[],
        domain: "present",
        name_zh: "聚光灯与鼠标特效",
        desc_zh: "双击 Ctrl 聚光灯/电影缩放、10 款点击水波纹与 9 款光标流光",
        icon: "sparkles",
    },
    BuiltinModuleSpec {
        id: "remote_boost",
        page_id: Some("remote_boost"),
        related_pages: &[],
        domain: "present",
        name_zh: "远程控制增强",
        desc_zh: "远控会话热键直通隧道、输入法净化与一键释放卡键急救",
        icon: "cast",
    },
];

/// 将 HotkeyDomainSpec.icon 映射为 assets_icons.rs 真实内置图标名
fn hotkey_domain_icon(raw_icon: &str) -> &'static str {
    match raw_icon {
        "clipboard" => "clipboard-list",
        "zap" => "zap",
        "scan-text" => "scan-text",
        "video" => "video",
        "folder-open" => "folder-open",
        "layout-grid" => "layout-grid",
        "mouse" => "mouse",
        _ => "command",
    }
}

fn hotkey_domain_key(id: HotkeyDomainId) -> &'static str {
    match id {
        HotkeyDomainId::Core => "core",
        HotkeyDomainId::PasteQueue => "paste_queue",
        HotkeyDomainId::PinOcr => "pin_ocr",
        HotkeyDomainId::Recording => "recording",
        HotkeyDomainId::Dialog => "dialog",
        HotkeyDomainId::WindowManager => "window_manager",
        HotkeyDomainId::Input => "input",
    }
}

/// 动作流专属带参数双语插值辅助（严格使用 `workflows.*` 键并在 RTL 下自动 LRI..PDI 隔离）
fn wf_tf(key: &str, zh: &str, en: &str, args: &[(&str, &str)]) -> String {
    let tmpl = i18n::t_or_str(key, zh, en);
    tools3000_settings_model::i18n::format_interpolated(&tmpl, args, is_rtl())
}

/// 识别原位翻译预设 ID（单源对齐 `/hotkeys/Translate In-Place`，兼容历史别名）
fn wf_is_translate_inplace_preset(id: &str) -> bool {
    id == "preset.translate_replace" || id == "preset.translate_inplace"
}

/// 将动作流图标名安全规范化为 assets_icons.rs 真实内置官方 Lucide SVG 名称
fn wf_safe_icon_name(raw: &str) -> &'static str {
    match raw.trim() {
        "languages" | "globe" => "globe",
        "sparkles" => "sparkles",
        "scan" | "scan-text" => "scan-text",
        "camera" => "camera",
        "check-square" | "square-check" => "square-check",
        "clipboard-list" => "clipboard-list",
        "file-text" => "file-text",
        "folder" => "folder",
        "code" => "code",
        "link" => "link",
        "search" => "search",
        "pin" => "pin",
        "type" => "type",
        _ => "zap",
    }
}

/// 动作流内置预设双语标题与人话描述映射（自定义动作流原样保留用户文案）
fn wf_localized_preset_meta(id: &str, raw_name: &str, raw_desc: &str) -> (String, String) {
    match id {
        "preset.translate_replace" | "preset.translate_inplace" => (
            i18n::t_or_str(
                "workflows.preset_translate_name",
                "无弹窗原位翻译替换",
                "In-Place Translate & Replace",
            ),
            i18n::t_or_str(
                "workflows.preset_translate_desc",
                "选中文本智能双语互译并直接替换原词（只读界面自动弹出轻量译文卡）",
                "Translate selected text and replace it silently in place (falls back to a light popup on read-only views)",
            ),
        ),
        "preset.clean_copy" => (
            i18n::t_or_str(
                "workflows.preset_clean_copy_name",
                "去除换行并净化复制",
                "Clean Line Breaks & Copy",
            ),
            i18n::t_or_str(
                "workflows.preset_clean_copy_desc",
                "自动合并 PDF 或网页复制带来的乱换行与多余空格，一键复制干净段落",
                "Join broken PDF/web line wraps and extra spaces into clean paragraphs on your clipboard",
            ),
        ),
        "preset.capture_ocr_copy" => (
            i18n::t_or_str(
                "workflows.preset_ocr_copy_name",
                "框选一步识字并复制",
                "Region OCR & Copy",
            ),
            i18n::t_or_str(
                "workflows.preset_ocr_copy_desc",
                "框选屏幕任意区域，离线高精度提取文字并直接写入剪贴板",
                "Drag over any screen region to extract text offline and copy it directly",
            ),
        ),
        "preset.capture_translate" => (
            i18n::t_or_str(
                "workflows.preset_ocr_translate_name",
                "框选一步原位译图",
                "Region OCR & Translate",
            ),
            i18n::t_or_str(
                "workflows.preset_ocr_translate_desc",
                "框选屏幕外语区域，离线识字并即刻展示双语译文",
                "Drag over foreign screen text for offline OCR and instant translation",
            ),
        ),
        "preset.send_to_todo" => (
            i18n::t_or_str(
                "workflows.preset_todo_name",
                "选中内容一键转待办",
                "Send Selection to To Do",
            ),
            i18n::t_or_str(
                "workflows.preset_todo_desc",
                "把当前选中的文字或文件直接加入 Tools3000 待办「我的一天」",
                "Add selected text or files straight into Tools3000 To Do (My Day)",
            ),
        ),
        _ => (raw_name.to_string(), raw_desc.to_string()),
    }
}

/// 由 sceneTag / inputSource 派生人话场景小胶囊（矢量图标 + 通俗中文/英文标签）
fn wf_scene_tag_meta(scene_tag: &str) -> (&'static str, String) {
    match scene_tag {
        "selected_text" => (
            "type",
            i18n::t_or_str("workflows.scene_selected_text", "选中文字时显示", "On Selected Text"),
        ),
        "selected_files" => (
            "folder",
            i18n::t_or_str("workflows.scene_selected_files", "选中文件时显示", "On Selected Files"),
        ),
        "region_capture" => (
            "scan-text",
            i18n::t_or_str("workflows.scene_region_capture", "框选屏幕触发", "Region Capture"),
        ),
        "clipboard" => (
            "clipboard-list",
            i18n::t_or_str("workflows.scene_clipboard", "读取剪贴板", "From Clipboard"),
        ),
        _ => (
            "sparkles",
            i18n::t_or_str("workflows.scene_smart_auto", "智能识别场景", "Smart Context"),
        ),
    }
}

/// 为不同文本动作流生成最贴切的逼真默认试跑样本（支持 `\n` 转义直观展示与编辑）
fn wf_default_sample_for_steps(steps: &[String]) -> &'static str {
    if steps.iter().any(|s| s == "extract_urls") {
        "Release notes: https://github.com/yuan278501381/tools3000 and docs https://tools3000.dev/guide"
    } else if steps.iter().any(|s| s == "base64_decode") {
        "VG9vbHMzMDAwOiBGYXN0LCBOYXRpdmUsIEVsZWdhbnQh"
    } else if steps.iter().any(|s| s == "url_decode") {
        "https://example.com/search?q=Tools3000%20%E5%8A%A8%E4%BD%9C%E6%B5%81&lang=zh-CN"
    } else {
        "Modern desktop work-\\nflows   demand instant,\\nzero-friction text\\nprocessing.\\n\\n支持 PDF 断行合并与\\n一键翻译处理。"
    }
}

/// 将单行输入框中直观输入的 `\n` / `\t` 转义展开为真实换行与制表符，便于试跑多行 PDF 样本
fn wf_expand_sample_escapes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek().copied() {
                Some('n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('r') => {
                    chars.next();
                    out.push('\r');
                }
                Some('t') => {
                    chars.next();
                    out.push('\t');
                }
                _ => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// 动作流沙盒试跑错误码的人话友好映射
fn wf_friendly_dry_run_error(err: &str) -> String {
    match err.trim() {
        "no_urls_found" => i18n::t_or_str(
            "workflows.sandbox_err_no_urls",
            "示例文本中未检测到可提取的网页链接",
            "No URLs detected in the sample text",
        ),
        "invalid_base64" => i18n::t_or_str(
            "workflows.sandbox_err_invalid_base64",
            "示例文本不是有效的 Base64 编码",
            "Sample text is not valid Base64",
        ),
        "empty_input" => i18n::t_or_str(
            "workflows.sandbox_err_empty",
            "请先输入示例文本后再试跑",
            "Enter sample text before running",
        ),
        other => crate::ipc_errors::friendly_backend_error(other),
    }
}

/// 独立离线预览模式下的纯文本步骤轻量试跑回退（联机时 100% 走真实 C++ `workflow.dryRun`）
fn wf_offline_dry_run_preview(steps: &[String], input: &str) -> Result<String, String> {
    let mut cur = input.to_string();
    for step in steps {
        match step.as_str() {
            "trim_text" => cur = cur.trim().to_string(),
            "clean_newlines" => {
                let norm = cur.replace("\r\n", "\n").replace('\r', "\n");
                let bytes = norm.as_bytes();
                let mut out = String::with_capacity(norm.len());
                let mut i = 0;
                while i < bytes.len() {
                    if bytes[i] == b'\n' {
                        let mut nl = 0;
                        while i < bytes.len() && bytes[i] == b'\n' {
                            nl += 1;
                            i += 1;
                        }
                        if nl >= 2 {
                            out.push_str("\n\n");
                        } else if out.ends_with('-') {
                            out.pop();
                        } else if let (Some(prev), Some(&next)) = (out.as_bytes().last().copied(), bytes.get(i)) {
                            if prev < 0x80
                                && next < 0x80
                                && !prev.is_ascii_whitespace()
                                && !next.is_ascii_whitespace()
                            {
                                out.push(' ');
                            }
                        }
                    } else {
                        let ch = norm[i..].chars().next().unwrap_or(' ');
                        out.push(ch);
                        i += ch.len_utf8();
                    }
                }
                cur = out;
            }
            "normalize_spaces" => {
                let mut out = String::with_capacity(cur.len());
                let mut prev_sp = false;
                for ch in cur.chars() {
                    if ch == ' ' || ch == '\t' {
                        if !prev_sp {
                            out.push(' ');
                            prev_sp = true;
                        }
                    } else {
                        out.push(ch);
                        prev_sp = false;
                    }
                }
                cur = out;
            }
            "to_uppercase" => cur = cur.to_ascii_uppercase(),
            "to_lowercase" => cur = cur.to_ascii_lowercase(),
            "extract_urls" => {
                let urls: Vec<&str> = cur
                    .split_whitespace()
                    .filter(|w| w.starts_with("http://") || w.starts_with("https://"))
                    .map(|w| w.trim_end_matches(&['.', ',', ';', ')', ']'][..]))
                    .collect();
                if urls.is_empty() {
                    return Err("no_urls_found".to_string());
                }
                cur = urls.join("\n");
            }
            "translate" => {
                return Err(i18n::t_or_str(
                    "workflows.sandbox_offline_translate_hint",
                    "翻译步骤需从 Tools3000.exe 联机运行",
                    "Translation steps require running inside Tools3000.exe",
                ));
            }
            _ => {}
        }
    }
    Ok(cur)
}

/// 动作流内置 5 条预设兜底（严格对齐 C++ ActionPipelineEngine::getBuiltinPresets()）
fn fallback_builtin_workflows() -> Vec<Value> {
    vec![
        json!({
            "id": "preset.translate_replace",
            "name": i18n::t_or_str("workflows.preset_translate_name", "无弹窗原位翻译替换", "In-Place Translate & Replace"),
            "description": i18n::t_or_str("workflows.preset_translate_desc", "选中文本智能双语互译并直接替换原词（只读界面自动弹出轻量译文卡）", "Translate selected text and replace it silently in place (falls back to a light popup on read-only views)"),
            "icon": "languages",
            "enabled": true,
            "builtinPreset": true,
            "input": "selected_text",
            "sceneTag": "selected_text",
            "steps": ["trim_text", "translate"],
            "output": "replace_inplace",
            "hotkey": "Alt+Shift+X"
        }),
        json!({
            "id": "preset.clean_copy",
            "name": i18n::t_or_str("workflows.preset_clean_copy_name", "去除换行并净化复制", "Clean Line Breaks & Copy"),
            "description": i18n::t_or_str("workflows.preset_clean_copy_desc", "自动合并 PDF 或网页复制带来的乱换行与多余空格，一键复制干净段落", "Join broken PDF/web line wraps and extra spaces into clean paragraphs on your clipboard"),
            "icon": "sparkles",
            "enabled": true,
            "builtinPreset": true,
            "input": "selected_text",
            "sceneTag": "selected_text",
            "steps": ["clean_newlines", "normalize_spaces", "trim_text"],
            "output": "copy_clipboard",
            "hotkey": ""
        }),
        json!({
            "id": "preset.capture_ocr_copy",
            "name": i18n::t_or_str("workflows.preset_ocr_copy_name", "框选一步识字并复制", "Region OCR & Copy"),
            "description": i18n::t_or_str("workflows.preset_ocr_copy_desc", "框选屏幕任意区域，离线高精度提取文字并直接写入剪贴板", "Drag over any screen region to extract text offline and copy it directly"),
            "icon": "scan-text",
            "enabled": true,
            "builtinPreset": true,
            "input": "region_capture",
            "sceneTag": "region_capture",
            "steps": ["ocr"],
            "output": "copy_clipboard",
            "hotkey": ""
        }),
        json!({
            "id": "preset.capture_translate",
            "name": i18n::t_or_str("workflows.preset_ocr_translate_name", "框选一步原位译图", "Region OCR & Translate"),
            "description": i18n::t_or_str("workflows.preset_ocr_translate_desc", "框选屏幕外语区域，离线识字并即刻展示双语译文", "Drag over foreign screen text for offline OCR and instant translation"),
            "icon": "camera",
            "enabled": true,
            "builtinPreset": true,
            "input": "region_capture",
            "sceneTag": "region_capture",
            "steps": ["ocr", "translate"],
            "output": "popup_translate",
            "hotkey": ""
        }),
        json!({
            "id": "preset.send_to_todo",
            "name": i18n::t_or_str("workflows.preset_todo_name", "选中内容一键转待办", "Send Selection to To Do"),
            "description": i18n::t_or_str("workflows.preset_todo_desc", "把当前选中的文字或文件直接加入 Tools3000 待办「我的一天」", "Add selected text or files straight into Tools3000 To Do (My Day)"),
            "icon": "check-square",
            "enabled": true,
            "builtinPreset": true,
            "input": "smart_auto",
            "sceneTag": "smart_auto",
            "steps": ["trim_text"],
            "output": "send_to_todo",
            "hotkey": ""
        }),
    ]
}

fn workflow_token_zh(tok: &str) -> String {
    match tok {
        "selected_text" => i18n::t_or_str("workflows.tok_selected_text", "选中文字", "Selected Text"),
        "selected_files" => i18n::t_or_str("workflows.tok_selected_files", "选中文件", "Selected Files"),
        "clipboard" => i18n::t_or_str("workflows.tok_clipboard", "剪贴板", "Clipboard"),
        "region_capture" => i18n::t_or_str("workflows.tok_region_capture", "框选屏幕", "Screen Region"),
        "smart_auto" => i18n::t_or_str("workflows.tok_smart_auto", "智能识别", "Smart Auto"),
        "trim_text" => i18n::t_or_str("workflows.tok_trim_text", "去首尾空格", "Trim Spaces"),
        "clean_newlines" => i18n::t_or_str("workflows.tok_clean_newlines", "去乱换行", "Clean Wraps"),
        "normalize_spaces" => i18n::t_or_str("workflows.tok_normalize_spaces", "合并多余空格", "Normalize Spaces"),
        "to_uppercase" => i18n::t_or_str("workflows.tok_to_uppercase", "转大写", "UPPERCASE"),
        "to_lowercase" => i18n::t_or_str("workflows.tok_to_lowercase", "转小写", "lowercase"),
        "url_encode" => i18n::t_or_str("workflows.tok_url_encode", "URL 编码", "URL Encode"),
        "url_decode" => i18n::t_or_str("workflows.tok_url_decode", "URL 解码", "URL Decode"),
        "base64_encode" => i18n::t_or_str("workflows.tok_base64_encode", "Base64 编码", "Base64 Encode"),
        "base64_decode" => i18n::t_or_str("workflows.tok_base64_decode", "Base64 解码", "Base64 Decode"),
        "extract_urls" => i18n::t_or_str("workflows.tok_extract_urls", "提取网址", "Extract URLs"),
        "ocr" => i18n::t_or_str("workflows.tok_ocr", "离线识字", "Offline OCR"),
        "translate" => i18n::t_or_str("workflows.tok_translate", "智能翻译", "Translate"),
        "replace_inplace" => i18n::t_or_str("workflows.tok_replace_inplace", "原位替换", "Replace In-Place"),
        "popup_translate" => i18n::t_or_str("workflows.tok_popup_translate", "弹出译文卡", "Translate Popup"),
        "copy_clipboard" => i18n::t_or_str("workflows.tok_copy_clipboard", "写入剪贴板", "Copy to Clipboard"),
        "web_search" => i18n::t_or_str("workflows.tok_web_search", "网页搜索", "Web Search"),
        "pin_clipboard" => i18n::t_or_str("workflows.tok_pin_clipboard", "桌面贴图", "Pin to Screen"),
        "send_to_todo" => i18n::t_or_str("workflows.tok_send_to_todo", "加入待办", "Add to To Do"),
        "toast" => i18n::t_or_str("workflows.tok_toast", "轻提示展示", "Show Toast"),
        _ => i18n::t_or_str("workflows.tok_custom_step", "自定义步骤", "Custom Step"),
    }
}

/// 离线兜底的常见文件管理器目录（联机时全量以 C++ detected 响应为准）
const FALLBACK_FILE_MANAGERS: &[(&str, &str)] = &[
    ("explorer", "Windows 资源管理器"),
    ("totalcmd", "Total Commander"),
    ("dopus", "Directory Opus"),
    ("onecommander", "OneCommander"),
    ("files", "Files App"),
    ("qdir", "Q-Dir"),
    ("xyplorer", "XYplorer"),
    ("freecommander", "FreeCommander XE"),
];

/// 自定义语言包导出基准语种清单（全量 16 种官方语种）
const OFFICIAL_EXPORT_BASE_LANGS: &[(&str, &str)] = &[
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("es", "Español"),
    ("pt-BR", "Português"),
    ("ru", "Русский"),
    ("it", "Italiano"),
    ("ar", "العربية"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("tr", "Türkçe"),
    ("vi", "Tiếng Việt"),
];

/// 将秒数格式化为清晰中文时长（如 45 秒 / 3 分钟 / 1 分 30 秒）
fn format_duration_zh(sec: u64) -> String {
    if sec >= 60 {
        let mins = sec / 60;
        let rem = sec % 60;
        if rem == 0 {
            i18n::tr_zh_fmt_str("{{count}} 分钟", &[("count", &format!("{}", mins))])
        } else {
            i18n::tr_zh_fmt_str("{{mins}} 分 {{rem}} 秒", &[("mins", &format!("{}", mins)), ("rem", &format!("{}", rem))])
        }
    } else {
        i18n::tr_zh_fmt_str("{{count}} 秒", &[("count", &format!("{}", sec))])
    }
}

impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 常规设置专属工作台 (general)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_general_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 消费本地异步 RPC 回调（不改 settings_view.rs）
        if let Some(res) = self.domains.remove("__fm_browse_draft") {
            if res.get("accepted").and_then(Value::as_bool).unwrap_or(false) {
                if let Some(exe) = res.get("exePath").and_then(Value::as_str).map(str::trim) {
                    if !exe.is_empty() {
                        let owned = exe.to_string();
                        let inp = self.get_or_create_input(
                            "fm-custom-exe",
                            &i18n::tr_zh_str("例如 C:\\Program Files\\TotalCmd\\TOTALCMD64.EXE"),
                            window,
                            cx,
                        );
                        inp.update(cx, |st, cx| st.set_value(owned.clone(), window, cx));
                        self.ui_strings.insert("fm_browse_tab".into(), "custom".into());
                        self.toast_text = Some((i18n::tr_zh_fmt_str("已选取程序路径：{{owned}}，点击「保存并启用」生效", &[("owned", &format!("{}", owned))]), false));
                    }
                }
            }
        }
        if let Some(meta) = self.domains.remove("__backup_meta") {
            self.ui_values.insert("backup_meta".into(), meta);
        }
        if let Some(res) = self.domains.remove("__bak_save_then_run") {
            let ok = res.get("success").and_then(Value::as_bool).unwrap_or(true);
            if ok {
                self.invoke_host_action_and_refresh(
                    "backup.backupNow",
                    json!({}),
                    i18n::tr_zh_str("已自动保存配置并完成本次云端快照备份"),
                    "general",
                    cx,
                );
                let payload = self.build_backup_payload(cx);
                self.fetch_rpc_into("_backup_snapshots", "backup.listSnapshots", payload, cx);
                self.fetch_rpc_into("__backup_meta", "backup.getSettings", json!({}), cx);
            } else {
                let err = res
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| i18n::tr_zh_str("保存云备份草稿失败，未触发立即备份"));
                self.toast_text = Some((err, true));
            }
        }
        if let Some(res) = self.domains.remove("__i18n_action_res") {
            let ok = res.get("success").and_then(Value::as_bool).unwrap_or(true);
            let canceled = res
                .get("cancelled")
                .or_else(|| res.get("canceled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !canceled {
                if ok {
                    if let Some(arr) = res.get("packs").and_then(Value::as_array) {
                        self.custom_lang_packs = arr.clone();
                    }
                    let msg = res
                        .get("message")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .or_else(|| {
                            res.get("packs")
                                .and_then(Value::as_array)
                                .map(|arr| i18n::tr_zh_fmt_str("已重载 {{count}} 个自定义语言包", &[("count", &format!("{}", arr.len()))]))
                        })
                        .or_else(|| {
                            res.get("path")
                                .and_then(Value::as_str)
                                .map(|p| i18n::tr_zh_fmt_str("语言包操作完成：{{p}}", &[("p", &format!("{}", p))]))
                        })
                        .unwrap_or_else(|| i18n::tr_zh_str("自定义语言包操作已完成"));
                    self.toast_text = Some((msg, false));
                    self.fetch_rpc_into("_custom_lang_packs", "i18n.listCustomPacks", json!({}), cx);
                    self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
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
                    let err = err_list
                        .or_else(|| res.get("error").and_then(Value::as_str).map(String::from))
                        .unwrap_or_else(|| i18n::tr_zh_str("语言包操作失败"));
                    self.toast_text = Some((err, true));
                }
            }
        }

        // 首次进入常规页静默拉取云备份密文保存标记（hasWebdavPassword / hasS3SecretKey / hasEncryptionPassphrase）
        if is_ipc_connected() && !self.ui_flags.get("backup_meta_requested").copied().unwrap_or(false) {
            self.ui_flags.insert("backup_meta_requested".into(), true);
            self.fetch_rpc_into("__backup_meta", "backup.getSettings", json!({}), cx);
        }

        let theme_cards = [
            ("system", i18n::tr_zh_str("跟随系统"), false, true),
            ("light", i18n::tr_zh_str("浅色模式"), false, false),
            ("dark", i18n::tr_zh_str("深色模式"), true, false),
        ];
        let canonical_accent = normalize_accent_id(&self.accent);
        let active_accent_label = i18n::tr_zh_str(find_accent_spec(canonical_accent).label_zh);
        let backdrop_cap = probe_backdrop_capabilities();

        let data_dir = self
            .domains
            .get("general")
            .and_then(|v| v.get("dataDirectory"))
            .and_then(Value::as_str)
            .or_else(|| self.system_info.get("dataDirectory").and_then(Value::as_str))
            .unwrap_or("%APPDATA%\\Tools3000")
            .to_string();
        let is_portable = self
            .system_info
            .get("isPortable")
            .and_then(Value::as_bool)
            .or_else(|| self.domains.get("general").and_then(|v| v.get("isPortable")).and_then(Value::as_bool))
            .unwrap_or(false);

        let is_simple = matches!(self.view_mode, SettingsViewMode::Simple);
        let open_fm = !is_simple || self.ui_flags.get("gen_simple_open_fm").copied().unwrap_or(false);
        let open_i18n = !is_simple || self.ui_flags.get("gen_simple_open_i18n").copied().unwrap_or(false);
        let open_engine = !is_simple || self.ui_flags.get("gen_simple_open_engine").copied().unwrap_or(false);
        let open_backup = !is_simple || self.ui_flags.get("gen_simple_open_backup").copied().unwrap_or(false);
        let open_privacy = !is_simple || self.ui_flags.get("gen_simple_open_privacy").copied().unwrap_or(false);
        let open_excl = !is_simple || self.ui_flags.get("gen_simple_open_excl").copied().unwrap_or(false);

        // 预先构建高阶工作台卡片，彻底避免闭包内重复借用 &mut self
        let fm_card_el = open_fm.then(|| self.render_file_manager_card(pal, is_narrow, window, cx).into_any_element());
        let i18n_card_el = open_i18n.then(|| self.render_custom_lang_packs_card(pal, is_narrow, cx).into_any_element());
        let engine_card_el = open_engine.then(|| {
            self.render_engine_and_data_dir_card(pal, is_portable, data_dir.clone(), cx)
                .into_any_element()
        });
        let backup_card_el = open_backup.then(|| self.render_cloud_backup_card(pal, is_narrow, cx).into_any_element());
        let privacy_card_el = open_privacy.then(|| self.render_privacy_transparency_card(pal, is_narrow, cx).into_any_element());
        let excl_card_el = open_excl.then(|| self.render_global_exclusions_card(pal, cx).into_any_element());

        // Simple 模式下用于折叠摘要行的实时状态文案
        let fm_summary = self
            .file_manager_config
            .pointer("/effective/displayName")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|s| i18n::tr_zh_fmt_str("当前：{{s}}", &[("s", &format!("{}", s))]))
            .unwrap_or_else(|| i18n::tr_zh_str("自动跟随系统默认"));
        let i18n_summary = i18n::tr_zh_fmt_str("已安装 {{count}} 个语言包", &[("count", &format!("{}", self.custom_lang_packs.len()))]);
        let engine_summary = format!(
            "{} · {}",
            if self.diag.warp_env_hint_applied {
                i18n::tr_zh_str("WARP 软渲染")
            } else {
                i18n::tr_zh_str("D3D11 硬件加速")
            },
            if is_portable { i18n::tr_zh_str("便携模式") } else { i18n::tr_zh_str("标准模式") }
        );
        let backup_summary = if self.backup_enabled {
            match self.backup_provider.as_str() {
                "webdav" => i18n::tr_zh_str("已启用 · WebDAV 网盘"),
                "s3" => i18n::tr_zh_str("已启用 · S3 对象存储"),
                _ => i18n::tr_zh_str("已启用 · 本地同步盘"),
            }
        } else {
            i18n::tr_zh_str("未启用云端同步")
        };
        let privacy_ping_on = self
            .privacy_ping_preview
            .get("anonymousPingEnabled")
            .and_then(Value::as_bool)
            .or_else(|| {
                self.domains
                    .get("general")
                    .and_then(|g| g.get("anonymousUpdatePing"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(true);
        let privacy_check_on = self
            .privacy_ping_preview
            .get("checkUpdatesEnabled")
            .and_then(Value::as_bool)
            .or_else(|| {
                self.domains
                    .get("general")
                    .and_then(|g| g.get("checkUpdates"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(true);
        let privacy_summary = if !privacy_check_on {
            i18n::tr_zh_str("离线零请求保护已生效")
        } else if !privacy_ping_on {
            i18n::tr_zh_str("匿名心跳已关闭 · 仅检查更新")
        } else {
            i18n::tr_zh_str("3 槽物理脱钩透明运行")
        };
        let excl_summary = i18n::tr_zh_fmt_str("{{count}} 个免打扰进程", &[("count", &format!("{}", self.global_exclusions.len()))]);
        let data_dir_quick = data_dir.clone();

        let mut page = v_flex()
            .gap(px(16.0))
            // 1. 外观与材质（中性主题预览卡 + 5 档表面材质 + 6 宝石强调色）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(14.0))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("外观与材质")),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("明暗模式、5 档表面材质与 6 款现代宝石强调色全域即时联动")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .children(theme_cards.into_iter().map(|(mid, label, is_dark, is_split)| {
                                let selected = self.theme_mode == mid;
                                let mode_id = mid.to_string();
                                let render_mini_pane = |dark_side: bool| {
                                    let frame_bg = if dark_side { rgb(0x0E1014) } else { rgb(0xF2F3F6) };
                                    let paper_bg = if dark_side { rgb(0x13151B) } else { rgb(0xFAFAFC) };
                                    let card_bg = if dark_side { rgb(0x1A1D25) } else { rgb(0xFFFFFF) };
                                    let line_col = if dark_side { rgb(0x3B4050) } else { rgb(0xD4D7DF) };
                                    h_flex()
                                        .flex_1()
                                        .h_full()
                                        .bg(frame_bg)
                                        .p(px(4.0))
                                        .gap(px(4.0))
                                        .child(
                                            v_flex()
                                                .w(px(20.0))
                                                .h_full()
                                                .pt(px(2.0))
                                                .gap(px(3.5))
                                                .child(div().w(px(14.0)).h(px(3.5)).rounded(px(1.5)).bg(pal.accent))
                                                .child(div().w(px(12.0)).h(px(2.5)).rounded(px(1.5)).bg(line_col))
                                                .child(div().w(px(10.0)).h(px(2.5)).rounded(px(1.5)).bg(line_col)),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .h_full()
                                                .rounded(px(4.0))
                                                .bg(paper_bg)
                                                .p(px(4.5))
                                                .gap(px(3.5))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .h(px(14.0))
                                                        .rounded(px(3.0))
                                                        .bg(card_bg)
                                                        .px(px(4.0))
                                                        .flex()
                                                        .items_center()
                                                        .child(div().w(px(22.0)).h(px(3.5)).rounded(px(2.0)).bg(line_col)),
                                                )
                                                .child(div().w_full().flex_1().rounded(px(3.0)).bg(card_bg)),
                                        )
                                };

                                v_flex()
                                    .id(SharedString::from(format!("theme-card-{mid}")))
                                    .relative()
                                    .flex_1()
                                    .p(px(8.0))
                                    .rounded(px(R_CARD))
                                    .cursor_pointer()
                                    .bg(pal.surface_bg)
                                    .when(selected, |el| el.border(px(1.5)).border_color(pal.accent))
                                    .when(!selected, |el| {
                                        el.border_1()
                                            .border_color(pal.border_subtle)
                                            .hover(move |s| s.border_color(pal.border_strong))
                                    })
                                    .gap(px(7.0))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.theme_mode = mode_id.clone();
                                        let dark = match mode_id.as_str() {
                                            "dark" => true,
                                            "light" => false,
                                            _ => detect_system_dark_mode(),
                                        };
                                        this.set_appearance(dark, this.accent.clone(), window, cx);
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "general.updateSettings",
                                                json!({ "theme": this.theme_mode }),
                                            );
                                        }
                                    }))
                                    .child(
                                        h_dir()
                                            .h(px(48.0))
                                            .w_full()
                                            .rounded(px(5.0))
                                            .overflow_hidden()
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .child(render_mini_pane(is_dark))
                                            .when(is_split, |r| r.child(render_mini_pane(true))),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(5.0))
                                            .when(selected, |r| {
                                                r.child(
                                                    div()
                                                        .size(px(14.0))
                                                        .rounded(px(99.0))
                                                        .bg(pal.accent)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(lucide_svg("check", 9.0).text_color(pal.on_accent)),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(if selected {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if selected {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .child(label),
                                            ),
                                    )
                            })),
                    )
                    .child(flat_divider(pal))
                    // ── 表面材质 5 档可视化选择（云母轻透 / 深层云母 / 磨砂亚克力 / 纯净瓷纸 / 护眼暖纸）──
                    .child(
                        v_flex()
                            .gap(px(9.0))
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh_str("表面材质")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("全局同步至设置中心、搜索与 To Do 窗口")),
                                            ),
                                    )
                                    .child(status_pill(
                                        if backdrop_cap.supports_win11_backdrop {
                                            pal.success
                                        } else {
                                            pal.warning
                                        },
                                        if backdrop_cap.supports_win11_backdrop {
                                            i18n::tr_zh_fmt_str("Win11 硬件云母就绪 (Build {{v1}})", &[("v1", &format!("{}", backdrop_cap.windows_build))])
                                        } else {
                                            i18n::tr_zh_str("当前环境自动平滑降级为纯净瓷纸")
                                        },
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .children(MATERIAL_PRESETS.iter().map(|spec| {
                                        let active = self.surface_material == spec.material;
                                        let target_mat = spec.material;
                                        let mat_id = spec.id.to_string();
                                        let base_desc = spec.localized_desc();
                                        let tip_desc = if spec.requires_win11_dwm && !backdrop_cap.supports_win11_backdrop {
                                            i18n::tr_zh_fmt_str(
                                                "{{desc}}（{{summary}}）",
                                                &[
                                                    ("desc", &base_desc),
                                                    ("summary", &i18n::tr_zh_str(&backdrop_cap.summary_zh)),
                                                ],
                                            )
                                        } else {
                                            base_desc
                                        };
                                        // 数据驱动材质视觉小样条（单一事实源 `MATERIAL_PRESETS`，零枚举硬编码）
                                        let swatch = material_preview_swatch(spec, pal.dark, pal);

                                        v_flex()
                                            .id(SharedString::from(format!("mat-card-{}", spec.id)))
                                            .flex_1()
                                            .min_w(px(118.0))
                                            .p(px(7.5))
                                            .rounded(px(R_CARD))
                                            .cursor_pointer()
                                            .bg(pal.surface_bg)
                                            .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                                            .when(!active, |el| {
                                                el.border_1()
                                                    .border_color(pal.border_subtle)
                                                    .hover(move |s| s.border_color(pal.border_strong))
                                            })
                                            .gap(px(6.0))
                                            .tooltip(move |w, cx| Tooltip::new(tip_desc.clone()).build(w, cx))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_surface_material(target_mat, window, cx);
                                                if is_ipc_connected() {
                                                    call_rpc_fire_and_forget(
                                                        "settings",
                                                        "general.updateSettings",
                                                        json!({ "surfaceMaterial": mat_id }),
                                                    );
                                                }
                                            }))
                                            .child(swatch)
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(4.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(if active {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .text_color(if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_primary
                                                            })
                                                            .child(spec.localized_label()),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(5.0))
                                                            .py(px(1.0))
                                                            .rounded(px(4.0))
                                                            .bg(if active {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.control_track
                                                            })
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(spec.localized_short_tag()),
                                                    ),
                                            )
                                    })),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("主题强调色")),
                            )
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .children(ACCENT_PRESETS.iter().map(|spec| {
                                        let active = canonical_accent == spec.id;
                                        let aid_s = spec.id.to_string();
                                        let dot_color = crate::theme_bridge::calibrated_rgb(spec.swatch_hex);
                                        let tip_lbl = i18n::tr_zh(spec.label_zh);
                                        div()
                                            .id(SharedString::from(format!("accent-{}", spec.id)))
                                            .size(px(26.0))
                                            .rounded(px(99.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .when(active, |el| el.border_2().border_color(dot_color))
                                            .when(!active, |el| {
                                                el.border_1()
                                                    .border_color(gpui_kit::transparent_black())
                                                    .hover(move |s| s.border_color(pal.border_strong))
                                            })
                                            .tooltip(move |w, cx| Tooltip::new(tip_lbl.clone()).build(w, cx))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_appearance(this.dark, aid_s.clone(), window, cx);
                                                if is_ipc_connected() {
                                                    call_rpc_fire_and_forget(
                                                        "settings",
                                                        "general.updateSettings",
                                                        json!({ "accentColor": aid_s }),
                                                    );
                                                }
                                            }))
                                            .child(div().size(px(18.0)).rounded(px(99.0)).bg(dot_color))
                                    }))
                                    .child(
                                        div()
                                            .pl(px(6.0))
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(active_accent_label),
                                    ),
                            ),
                    ),
            );

        if is_simple {
            // Simple 模式：首屏聚焦外观与常用快捷入口，低频高阶工作台折叠为可按需展开的摘要行
            let rows: Vec<(
                &'static str,
                &'static str,
                String,
                String,
                bool,
                Option<gpui_kit::AnyElement>,
            )> = vec![
                (
                    "gen_simple_open_fm",
                    "folder-open",
                    i18n::tr_zh_str("默认文件管理器协同"),
                    fm_summary,
                    open_fm,
                    fm_card_el,
                ),
                (
                    "gen_simple_open_i18n",
                    "globe",
                    i18n::tr_zh_str("自定义语言包管理器 (.t3klang.json)"),
                    i18n_summary,
                    open_i18n,
                    i18n_card_el,
                ),
                (
                    "gen_simple_open_engine",
                    "cpu",
                    i18n::tr_zh_str("运行模式与数据目录"),
                    engine_summary,
                    open_engine,
                    engine_card_el,
                ),
                (
                    "gen_simple_open_backup",
                    "cloud",
                    i18n::tr_zh_str("三通道云端配置备份与加密同步"),
                    backup_summary,
                    open_backup,
                    backup_card_el,
                ),
                (
                    "gen_simple_open_privacy",
                    "shield",
                    i18n::tr_zh_str("隐私与数据透明 · 3 槽脱钩心跳预览"),
                    privacy_summary,
                    open_privacy,
                    privacy_card_el,
                ),
                (
                    "gen_simple_open_excl",
                    "shield-check",
                    i18n::tr_zh_str("全局免打扰排除应用名单"),
                    excl_summary,
                    open_excl,
                    excl_card_el,
                ),
            ];

            page = page
                .child(
                    elevated_card(pal)
                        .p(px(14.0))
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(lucide_svg("zap", 14.5).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh_str("快捷入口")),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .child(
                                            std_button("gen-q-plugins", i18n::tr_zh_str("功能模块"), BTN_H_COMPACT)
                                                .outline()
                                                .icon(t3k_btn_icon("boxes"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.navigate("plugins", None, cx);
                                                })),
                                        )
                                        .child(
                                            std_button("gen-q-hotkeys", i18n::tr_zh_str("快捷键一览"), BTN_H_COMPACT)
                                                .outline()
                                                .icon(t3k_btn_icon("command"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.navigate("hotkeys", None, cx);
                                                })),
                                        )
                                        .child(
                                            std_button("gen-q-perf", i18n::tr_zh_str("性能与内存"), BTN_H_COMPACT)
                                                .outline()
                                                .icon(t3k_btn_icon("memory-stick"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.navigate("performance", None, cx);
                                                })),
                                        )
                                        .child(
                                            std_button("gen-q-datadir", i18n::tr_zh_str("打开数据目录"), BTN_H_COMPACT)
                                                .ghost()
                                                .icon(t3k_btn_icon("folder-open"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "system.openFolder",
                                                        json!({ "path": data_dir_quick }),
                                                        i18n::tr_zh_str("已打开 Tools3000 配置与数据目录"),
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        ),
                )
                .child(section_heading(i18n::tr_zh_str("进阶系统与同步工作台（按需点击展开）"), pal).text_start_dir());

            for (flag_key, icon_name, title, summary, is_open, card_opt) in rows {
                page = page.child(
                    v_flex()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .id(SharedString::from(format!("gen-srow-{flag_key}")))
                                .w_full()
                                .px(px(14.0))
                                .py(px(10.5))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(if is_open { pal.accent } else { pal.border_subtle })
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let cur = this.ui_flags.get(flag_key).copied().unwrap_or(false);
                                    this.ui_flags.insert(flag_key.to_string(), !cur);
                                    cx.notify();
                                }))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .items_center()
                                        .child(lucide_svg(icon_name, 14.5).text_color(pal.text_secondary))
                                        .child(truncated_text_with_tooltip(
                                            SharedString::from(format!("gen-stitle-{flag_key}")),
                                            title,
                                            13.0,
                                            FontWeight::SEMIBOLD,
                                            pal.text_primary,
                                        )),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(status_pill(pal.text_muted, summary, pal))
                                        .child(
                                            lucide_svg(
                                                if is_open { "chevron-down" } else { icon_chevron_forward() },
                                                14.0,
                                            )
                                            .text_color(pal.text_muted),
                                        ),
                                ),
                        )
                        .when_some(card_opt, |c, el| c.child(el)),
                );
            }
        } else {
            // Standard / Advanced 模式：完整直显全部系统工作台
            page = page
                .when_some(fm_card_el, |c, el| c.child(el))
                .when_some(i18n_card_el, |c, el| c.child(el))
                .when_some(engine_card_el, |c, el| c.child(el))
                .when_some(backup_card_el, |c, el| c.child(el))
                .when_some(privacy_card_el, |c, el| c.child(el))
                .when_some(excl_card_el, |c, el| c.child(el));
        }

        // 底部独立紧凑「帮助与初始化引导」区域（从外观卡剥离的重开新手引导入口）
        page.child(
            elevated_card(pal)
                .p(px(14.0))
                .child(
                    h_dir()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(9.0))
                                .items_center()
                                .child(lucide_svg("compass", 15.0).text_color(pal.text_secondary))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(1.5))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh_str("帮助与初始化引导")),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("随时重新浏览界面视图层级、主题材质与核心功能快速上手指引")),
                                        ),
                                ),
                        )
                        .child(
                            std_button("gen-reopen-onboarding", i18n::tr_zh_str("重开新手引导"), BTN_H_COMPACT)
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("compass"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_onboarding_modal(cx);
                                })),
                        ),
                ),
        )
    }

    fn render_engine_and_data_dir_card(
        &self,
        pal: GpuiPalette,
        is_portable: bool,
        data_dir: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("运行环境与数据目录")),
                                    )
                                    .child(status_pill(
                                        if is_portable { pal.accent } else { pal.success },
                                        if is_portable { i18n::tr_zh_str("便携模式") } else { i18n::tr_zh_str("标准安装模式") },
                                        pal,
                                    )),
                            )
                            .child(div().text_size(px(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_fmt_str("{{name}} · {{v2}} · 当前宿主内存 {{size}} MB", &[("name", &format!("{}", self.diag.gpu.primary_adapter_name)), ("v2", &format!("{}", if self.diag.warp_env_hint_applied {
                                    i18n::tr_zh_str("WARP 软渲染")
                                } else {
                                    i18n::tr_zh_str("D3D11 硬件加速")
                                })), ("size", &format!("{:.1}", current_working_set_mb()))]))),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button("gen-goto-perf", i18n::tr_zh_str("性能与内存治理"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("memory-stick"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.navigate("performance", None, cx);
                                    })),
                            ),
                    ),
            )
            .child(flat_divider(pal))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("hard-drive", 14.0).text_color(pal.text_muted))
                            .child(
                                truncated_text_with_tooltip(
                                    "gen-datadir-text",
                                    i18n::tr_zh_fmt_str("配置与数据目录：{{data_dir}}", &[("data_dir", &format!("{}", data_dir))]),
                                    12.2,
                                    FontWeight::MEDIUM,
                                    pal.text_secondary,
                                )
                                .flex_1(),
                            ),
                    )
                    .child(
                        std_button("gen-open-datadir", i18n::tr_zh_str("打开数据目录"), BTN_H_COMPACT)
                            .ghost()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("folder-open"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.invoke_host_action(
                                    "system.openFolder",
                                    json!({ "path": data_dir }),
                                    i18n::tr_zh_str("已打开 Tools3000 配置与数据目录"),
                                    cx,
                                );
                            })),
                    ),
            )
    }

    fn render_file_manager_card(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let fm_mode = self
            .file_manager_config
            .get("mode")
            .or_else(|| self.file_manager_config.pointer("/config/mode"))
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string();
        let fm_preset_id = self
            .file_manager_config
            .get("presetId")
            .or_else(|| self.file_manager_config.pointer("/config/presetId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_effective_name = self
            .file_manager_config
            .pointer("/effective/displayName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_effective_source = self
            .file_manager_config
            .pointer("/effective/source")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_fallback_reason = self
            .file_manager_config
            .pointer("/effective/fallbackReason")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let fm_custom_exe_backend = self
            .file_manager_config
            .get("customExePath")
            .or_else(|| self.file_manager_config.pointer("/config/customExePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_custom_folder_args_backend = self
            .file_manager_config
            .get("customOpenFolderArgs")
            .or_else(|| self.file_manager_config.pointer("/config/customOpenFolderArgs"))
            .and_then(Value::as_str)
            .unwrap_or("\"{path}\"")
            .to_string();
        let fm_custom_select_args_backend = self
            .file_manager_config
            .get("customSelectFileArgs")
            .or_else(|| self.file_manager_config.pointer("/config/customSelectFileArgs"))
            .and_then(Value::as_str)
            .unwrap_or("/select,\"{path}\"")
            .to_string();

        // 惰性初始化 3 个自定义命令草稿输入框，仅首次或后端值发生变化时同步
        let exe_inp = self.get_or_create_input(
            "fm-custom-exe",
            &i18n::tr_zh_str("例如 C:\\Program Files\\TotalCmd\\TOTALCMD64.EXE"),
            window,
            cx,
        );
        let folder_args_inp = self.get_or_create_input(
            "fm-custom-folder-args",
            &i18n::tr_zh_str("打开目录参数，例如 \"{path}\""),
            window,
            cx,
        );
        let select_args_inp = self.get_or_create_input(
            "fm-custom-select-args",
            &i18n::tr_zh_str("选中文件参数，例如 /select,\"{path}\""),
            window,
            cx,
        );
        let backend_sig = format!(
            "{fm_custom_exe_backend}|{fm_custom_folder_args_backend}|{fm_custom_select_args_backend}"
        );
        if self.ui_strings.get("fm_custom_synced_sig").map(String::as_str) != Some(backend_sig.as_str()) {
            self.ui_strings.insert("fm_custom_synced_sig".into(), backend_sig);
            let e_v = fm_custom_exe_backend.clone();
            let f_v = fm_custom_folder_args_backend.clone();
            let s_v = fm_custom_select_args_backend.clone();
            exe_inp.update(cx, |st, cx| st.set_value(e_v, window, cx));
            folder_args_inp.update(cx, |st, cx| st.set_value(f_v, window, cx));
            select_args_inp.update(cx, |st, cx| st.set_value(s_v, window, cx));
        }

        // 3 态浏览分段器（默认跟随后端 mode，仅切视图不立即写后端）
        let default_tab = if fm_mode.eq_ignore_ascii_case("custom") {
            "custom"
        } else if fm_mode.eq_ignore_ascii_case("preset") {
            "preset"
        } else {
            "auto"
        };
        let browse_tab = self
            .ui_strings
            .get("fm_browse_tab")
            .cloned()
            .unwrap_or_else(|| default_tab.to_string());

        let fm_detected: Vec<Value> = self
            .file_manager_config
            .get("detected")
            .or_else(|| self.file_manager_config.get("detectedManagers"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        // 构造动态管理器清单：联机时 100% 展示后端 detected 全量条目（含 11+ 款），离线时优雅兜底
        struct FmEntry {
            id: String,
            name: String,
            installed: bool,
            exe_path: String,
        }
        let entries: Vec<FmEntry> = if !fm_detected.is_empty() {
            fm_detected
                .iter()
                .filter_map(|item| {
                    let id = item.get("id").and_then(Value::as_str)?.trim().to_string();
                    if id.is_empty() {
                        return None;
                    }
                    let name = item
                        .get("displayName")
                        .or_else(|| item.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or(&id)
                        .to_string();
                    let installed = item
                        .get("installed")
                        .or_else(|| item.get("detected"))
                        .or_else(|| item.get("available"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let exe_path = item
                        .get("exePath")
                        .or_else(|| item.get("path"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Some(FmEntry {
                        id,
                        name,
                        installed,
                        exe_path,
                    })
                })
                .collect()
        } else {
            FALLBACK_FILE_MANAGERS
                .iter()
                .map(|(id, name)| FmEntry {
                    id: (*id).to_string(),
                    name: i18n::tr_zh_str(name),
                    installed: *id == "explorer",
                    exe_path: String::new(),
                })
                .collect()
        };
        let installed_count = entries.iter().filter(|e| e.installed).count();

        let effective_summary = if !fm_effective_name.is_empty() {
            let src_zh = match fm_effective_source.as_str() {
                "custom" => i18n::tr_zh_str("自定义命令"),
                "preset" => i18n::tr_zh_str("指定预设"),
                "auto" | "system" | "default" => i18n::tr_zh_str("自动探测"),
                "fallback" => i18n::tr_zh_str("安全回退"),
                _ => String::new(),
            };
            if src_zh.is_empty() {
                i18n::tr_zh_fmt_str("当前生效：{{fm_effective_name}}", &[("fm_effective_name", &format!("{}", fm_effective_name))])
            } else {
                i18n::tr_zh_fmt_str("当前生效：{{fm_effective_name}}（{{src_zh}}）", &[("fm_effective_name", &format!("{}", fm_effective_name)), ("src_zh", &format!("{}", src_zh))])
            }
        } else if fm_mode.eq_ignore_ascii_case("custom") && !fm_custom_exe_backend.is_empty() {
            i18n::tr_zh_fmt_str("当前自定义程序：{{fm_custom_exe_backend}}", &[("fm_custom_exe_backend", &format!("{}", fm_custom_exe_backend))])
        } else {
            i18n::tr_zh_str("当前模式：自动跟随系统默认文件管理器")
        };

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("默认文件管理器协同")),
                                    )
                                    .child(status_pill(
                                        pal.accent,
                                        i18n::tr_zh_fmt_str("已探测 {{installed_count}}/{{count}} 款", &[("installed_count", &format!("{}", installed_count)), ("count", &format!("{}", entries.len()))]),
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("用于搜索定位文件、截图历史打开目录与全局路径跳转")),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("fm-refresh-detect", i18n::tr_zh_str("重新探测"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into(
                                            "_file_manager",
                                            "general.getFileManagerConfig",
                                            json!({ "forceRefresh": true }),
                                            cx,
                                        );
                                        this.toast_text = Some((i18n::tr_zh_str("正在重新扫描本机已安装的文件管理器..."), false));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("fm-test-open", i18n::tr_zh_str("测试打开"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "general.testFileManager",
                                            json!({}),
                                            i18n::tr_zh_str("已使用当前生效的文件管理器打开测试目录"),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 生效状态条 + 回退警告条
            .child(
                h_dir()
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("folder-open", 14.0).text_color(pal.accent_text))
                            .child(
                                truncated_text_with_tooltip(
                                    "fm-effective-summary",
                                    effective_summary,
                                    12.4,
                                    FontWeight::MEDIUM,
                                    pal.text_primary,
                                )
                                .flex_1(),
                            ),
                    )
                    .child(status_pill(
                        pal.text_muted,
                        match fm_mode.as_str() {
                            "custom" => i18n::tr_zh_str("模式：自定义命令"),
                            "preset" => i18n::tr_zh_str("模式：指定管理器"),
                            _ => i18n::tr_zh_str("模式：跟随系统"),
                        },
                        pal,
                    )),
            )
            .when(!fm_fallback_reason.is_empty(), |col| {
                col.child(
                    h_dir()
                        .w_full()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x22 } else { 0x18 }))
                        .border_1()
                        .border_color(hex_alpha(0xF59E0B, 0x70))
                        .gap(px(8.0))
                        .items_center()
                        .child(lucide_svg("circle-alert", 14.5).text_color(pal.warning))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_primary)
                                .child(i18n::tr_zh_fmt_str("已触发安全回退：{{fm_fallback_reason}}", &[("fm_fallback_reason", &format!("{}", fm_fallback_reason))])),
                        ),
                )
            })
            // 3 态浏览分段器
            .child(
                segmented_track(pal)
                    .w_full()
                    .child(
                        segmented_item("fm-tab-auto", i18n::tr_zh_str("跟随系统自动探测"), browse_tab == "auto", 26.0, pal)
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings.insert("fm_browse_tab".into(), "auto".into());
                                this.invoke_host_action_and_refresh(
                                    "general.updateFileManagerConfig",
                                    json!({ "mode": "auto" }),
                                    i18n::tr_zh_str("已切换为跟随系统自动探测文件管理器"),
                                    "general",
                                    cx,
                                );
                            })),
                    )
                    .child(
                        segmented_item(
                            "fm-tab-preset",
                            i18n::tr_zh_fmt_str("已安装管理器 ({{count}})", &[("count", &format!("{}", entries.len()))]),
                            browse_tab == "preset",
                            26.0,
                            pal,
                        )
                        .flex_1()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_strings.insert("fm_browse_tab".into(), "preset".into());
                            cx.notify();
                        })),
                    )
                    .child(
                        segmented_item("fm-tab-custom", i18n::tr_zh_str("自定义启动命令"), browse_tab == "custom", 26.0, pal)
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings.insert("fm_browse_tab".into(), "custom".into());
                                cx.notify();
                            })),
                    ),
            )
            // 模式面板主体
            .child(match browse_tab.as_str() {
                "auto" => h_dir()
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .gap(px(8.0))
                    .items_center()
                    .child(lucide_svg("sparkles", 14.0).text_color(pal.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_secondary)
                            .child(i18n::tr_zh_str("自动识别系统默认第三方文件管理器（如 Directory Opus、Files、OneCommander 等），未设置时回落至 Windows 资源管理器。")),
                    )
                    .into_any_element(),
                "custom" => v_flex()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("自定义可执行程序路径")),
                            )
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(Input::new(&exe_inp).cleanable(true)))
                                    .child(
                                        std_button("fm-browse-custom-exe", i18n::tr_zh_str("浏览 EXE..."), BTN_H_STANDARD)
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("folder"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text =
                                                        Some((i18n::tr_zh_str("独立预览模式无法打开本地文件选择器"), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                this.fetch_rpc_into(
                                                    "__fm_browse_draft",
                                                    "general.browseFileManagerExe",
                                                    json!({}),
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("打开目录启动参数")),
                                    )
                                    .child(Input::new(&folder_args_inp).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("定位选中文件启动参数")),
                                    )
                                    .child(Input::new(&select_args_inp).cleanable(true)),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("支持参数占位符：")),
                                    )
                                    .child(kbd_cap("{path}", pal))
                                    .child(div().text_size(px(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("完整路径")))
                                    .child(kbd_cap("{dir}", pal))
                                    .child(div().text_size(px(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("父目录")))
                                    .child(kbd_cap("{name}", pal))
                                    .child(div().text_size(px(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("文件名"))),
                            )
                            .child(
                                std_button("fm-save-custom", i18n::tr_zh_str("保存并启用自定义程序"), BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("check"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let exe = exe_inp.read(cx).value().trim().to_string();
                                        if exe.is_empty() {
                                            this.toast_text =
                                                Some((i18n::tr_zh_str("请先填写或浏览选择自定义文件管理器可执行文件 (.exe)"), true));
                                            cx.notify();
                                            return;
                                        }
                                        let open_args = folder_args_inp.read(cx).value().trim().to_string();
                                        let sel_args = select_args_inp.read(cx).value().trim().to_string();
                                        this.invoke_host_action_and_refresh(
                                            "general.updateFileManagerConfig",
                                            json!({
                                                "mode": "custom",
                                                "customExePath": exe,
                                                "customOpenFolderArgs": open_args,
                                                "customSelectFileArgs": sel_args,
                                            }),
                                            i18n::tr_zh_str("已保存并启用自定义文件管理器"),
                                            "general",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element(),
                _ => h_dir()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(entries.into_iter().map(|entry| {
                        let active = fm_mode.eq_ignore_ascii_case("preset")
                            && fm_preset_id.eq_ignore_ascii_case(&entry.id);
                        let pid = entry.id.clone();
                        let display_name = entry.name.clone();
                        let label = if entry.installed {
                            i18n::tr_zh_fmt_str("{{name}} · 已安装", &[("name", &format!("{}", entry.name))])
                        } else {
                            entry.name.clone()
                        };
                        let tip_path = if entry.exe_path.is_empty() {
                            if entry.installed {
                                i18n::tr_zh_fmt_str("{{name}}（系统已探测可用）", &[("name", &format!("{}", entry.name))])
                            } else {
                                i18n::tr_zh_fmt_str("{{name}}（当前未探测到安装路径，选中后将按需探测或回退资源管理器）", &[("name", &format!("{}", entry.name))])
                            }
                        } else {
                            i18n::tr_zh_fmt_str("{{name}} · 路径：{{path}}", &[("name", &format!("{}", entry.name)), ("path", &format!("{}", entry.exe_path))])
                        };
                        selectable_chip(
                            SharedString::from(format!("fm-preset-{}", entry.id)),
                            label,
                            active,
                            pal,
                        )
                        .tooltip(move |w, cx| Tooltip::new(tip_path.clone()).build(w, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.invoke_host_action_and_refresh(
                                "general.updateFileManagerConfig",
                                json!({ "mode": "preset", "presetId": pid }),
                                i18n::tr_zh_fmt_str("已切换默认文件管理器为：{{display_name}}", &[("display_name", &format!("{}", display_name))]),
                                "general",
                                cx,
                            );
                        }))
                    }))
                    .into_any_element(),
            })
    }

    fn render_custom_lang_packs_card(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let expanded = self.ui_flags.get("i18n_packs_open").copied().unwrap_or(false);
        let export_mode_raw = self
            .ui_strings
            .get("i18n_export_mode")
            .map(String::as_str)
            .unwrap_or("current");
        let export_mode = match export_mode_raw {
            "template" | "new-language" => "template".to_string(),
            _ => "current".to_string(),
        };
        let export_base_raw = self
            .ui_strings
            .get("i18n_export_base")
            .map(String::as_str)
            .unwrap_or("zh-CN");
        let export_base = if export_base_raw.eq_ignore_ascii_case("en-US") {
            "en".to_string()
        } else {
            export_base_raw.to_string()
        };
        let active_lang = self
            .domains
            .get("general")
            .and_then(|v| v.get("language"))
            .and_then(Value::as_str)
            .unwrap_or(&self.lang)
            .to_string();

        elevated_card(pal)
            .id("gen-i18n-packs-card")
            .p(px(16.0))
            .gap(px(12.0))
            // 原生支持直接拖放 .json / .t3klang.json 自定义语言包文件安装并热切换
            .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, _, cx| {
                let dropped = paths.paths();
                if dropped.is_empty() {
                    return;
                }
                let json_path = dropped.iter().find(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("json"))
                        .unwrap_or(false)
                });
                let Some(target) = json_path else {
                    this.toast_text = Some((
                        i18n::tr_zh_str("请拖入 .json 或 .t3klang.json 格式的自定义语言包文件"),
                        true,
                    ));
                    cx.notify();
                    return;
                };
                if !is_ipc_connected() {
                    this.toast_text = Some((i18n::tr_zh_str("独立预览模式无法导入本地语言包"), true));
                    cx.notify();
                    return;
                }
                let path_str = target.to_string_lossy().to_string();
                let fname = target
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| i18n::tr_zh_str("语言包文件"));
                this.toast_text = Some((i18n::tr_zh_fmt_str("正在校验并导入语言包：{{fname}}...", &[("fname", &format!("{}", fname))]), false));
                this.fetch_rpc_into(
                    "__i18n_action_res",
                    "i18n.importLanguagePack",
                    json!({ "filePath": path_str, "activate": true }),
                    cx,
                );
                cx.notify();
            }))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(lucide_svg("globe", 15.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("自定义语言包管理器 (.t3klang.json)")),
                                    )
                                    .child(status_pill(
                                        if self.custom_lang_packs.is_empty() {
                                            pal.text_muted
                                        } else {
                                            pal.accent
                                        },
                                        i18n::tr_zh_fmt_str("已安装 {{count}} 个", &[("count", &format!("{}", self.custom_lang_packs.len()))]),
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("支持精校官方译文或贡献全新社区语种，可直接将 .json 语言包文件拖入本卡片即时安装生效")),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("i18n-import-btn", i18n::tr_zh_str("导入语言包"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("upload"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some((i18n::tr_zh_str("独立预览模式无法导入本地语言包"), true));
                                            cx.notify();
                                            return;
                                        }
                                        this.fetch_rpc_into(
                                            "__i18n_action_res",
                                            "i18n.importLanguagePack",
                                            json!({ "activate": true }),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("i18n-reload-top-btn", i18n::tr_zh_str("重载语言包"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some((i18n::tr_zh_str("独立预览模式无法重载本地语言包"), true));
                                            cx.notify();
                                            return;
                                        }
                                        this.fetch_rpc_into(
                                            "__i18n_action_res",
                                            "i18n.reloadCustomPacks",
                                            json!({}),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button(
                                    "i18n-toggle-panel",
                                    if expanded { i18n::tr_zh_str("收起管理面板") } else { i18n::tr_zh_str("管理与导出") },
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon(if expanded {
                                    "chevron-down"
                                } else {
                                    icon_chevron_forward()
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let cur = this.ui_flags.get("i18n_packs_open").copied().unwrap_or(false);
                                    this.ui_flags.insert("i18n_packs_open".into(), !cur);
                                    if !cur {
                                        this.fetch_rpc_into(
                                            "_custom_lang_packs",
                                            "i18n.listCustomPacks",
                                            json!({}),
                                            cx,
                                        );
                                    }
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .when(expanded, |card| {
                card.child(flat_divider(pal))
                    // 拖放安装提示区
                    .child(
                        h_dir()
                            .w_full()
                            .px(px(12.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .gap(px(8.0))
                            .items_center()
                            .child(lucide_svg("upload", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("将 .t3klang.json 或 .json 语言包文件直接拖放到本卡片任意区域，即可自动校验安装并激活。")),
                            ),
                    )
                    // 导出模式 + 操作按钮区
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("导出模式：")),
                                    )
                                    .child(
                                        segmented_track(pal)
                                            .child(
                                                segmented_item(
                                                    "i18n-exp-current",
                                                    i18n::tr_zh_str("精校官方词条"),
                                                    export_mode == "current",
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings
                                                        .insert("i18n_export_mode".into(), "current".into());
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_item(
                                                    "i18n-exp-template",
                                                    i18n::tr_zh_str("新建语言模板"),
                                                    export_mode == "template",
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings
                                                        .insert("i18n_export_mode".into(), "template".into());
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child({
                                        let export_base_click = export_base.clone();
                                        let export_mode_click = export_mode.clone();
                                        std_button("i18n-export-btn", i18n::tr_zh_str("导出语言包"), BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("download"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mode = export_mode_click.clone();
                                                let base = export_base_click.clone();
                                                let ui_entries = crate::i18n::export_entries_for_base(&base);
                                                this.fetch_rpc_into(
                                                    "__i18n_action_res",
                                                    "i18n.exportLanguagePack",
                                                    json!({
                                                        "baseLang": base,
                                                        "mode": mode,
                                                        "uiEntries": ui_entries
                                                    }),
                                                    cx,
                                                );
                                            }))
                                    })
                                    .child(
                                        std_button("i18n-open-dir", i18n::tr_zh_str("打开目录"), BTN_H_COMPACT)
                                            .ghost()
                                            .icon(t3k_btn_icon("folder-open"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "i18n.openCustomPacksFolder",
                                                    json!({}),
                                                    i18n::tr_zh_str("已打开自定义语言包目录"),
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    // 基准语种全量 16 种官方语种选择矩阵
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("导出基准语种（16 种官方语种）")),
                            )
                            .child(
                                h_dir()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .children(OFFICIAL_EXPORT_BASE_LANGS.iter().map(|(code, native)| {
                                        let active = export_base.eq_ignore_ascii_case(code);
                                        let next_code = (*code).to_string();
                                        selectable_chip(
                                            SharedString::from(format!("i18n-base-{code}")),
                                            format!("{native} ({code})"),
                                            active,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui_strings
                                                .insert("i18n_export_base".into(), next_code.clone());
                                            cx.notify();
                                        }))
                                    })),
                            ),
                    )
                    // 已安装语言包列表
                    .child(if self.custom_lang_packs.is_empty() {
                        div()
                            .px(px(12.0))
                            .py(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("尚未安装自定义语言包。点击上方「导出语言包」即可生成 .t3klang.json 文件开始定制，或直接拖入社区分享包。"))
                            .into_any_element()
                    } else {
                        v_flex()
                            .rounded(px(R_CONTROL))
                            .border_1()
                            .border_color(pal.border_hairline)
                            .overflow_hidden()
                            .children(self.custom_lang_packs.iter().enumerate().map(|(i, pack)| {
                                let pid = pack
                                    .get("id")
                                    .or_else(|| pack.get("code"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let is_official_override = pack
                                    .get("isOfficialOverride")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let official_tag = pack
                                    .get("officialTag")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                // 激活自定义语言包写入 language 时必须带 custom: 前缀（官方覆写包使用对应官方标签）
                                let lang_pref = if is_official_override && !official_tag.is_empty() {
                                    official_tag
                                } else if pid.starts_with("custom:") {
                                    pid.clone()
                                } else {
                                    format!("custom:{pid}")
                                };
                                let name = pack
                                    .get("nativeName")
                                    .or_else(|| pack.get("name"))
                                    .and_then(Value::as_str)
                                    .unwrap_or(&pid)
                                    .to_string();
                                let author = pack.get("author").and_then(Value::as_str).unwrap_or("");
                                let ver = pack.get("version").and_then(Value::as_str).unwrap_or("");
                                let entry_count = pack
                                    .get("entryCount")
                                    .or_else(|| pack.get("uiEntryCount"))
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0);
                                let is_active = !pid.is_empty()
                                    && (active_lang.eq_ignore_ascii_case(&lang_pref)
                                        || (is_official_override && active_lang.eq_ignore_ascii_case(&pid)));
                                let lang_pref_act = lang_pref.clone();
                                let name_act = name.clone();
                                let pid_del = pid.clone();
                                let name_del = name.clone();

                                let mut meta_parts = vec![pid.clone()];
                                if !author.is_empty() {
                                    meta_parts.push(i18n::tr_zh_fmt_str("作者 {{author}}", &[("author", &format!("{}", author))]));
                                }
                                if !ver.is_empty() {
                                    meta_parts.push(format!("v{ver}"));
                                }
                                if entry_count > 0 {
                                    meta_parts.push(i18n::tr_zh_fmt_str("{{entry_count}} 条译文", &[("entry_count", &format!("{}", entry_count))]));
                                }

                                h_dir()
                                    .px(px(12.0))
                                    .py(px(9.0))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                h_dir()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .min_w_0()
                                                    .child(truncated_text_with_tooltip(
                                                        SharedString::from(format!("i18n-pack-name-{i}")),
                                                        name,
                                                        12.8,
                                                        FontWeight::SEMIBOLD,
                                                        pal.text_primary,
                                                    ))
                                                    .when(is_active, |r| {
                                                        r.child(status_pill(pal.success, i18n::tr_zh_str("当前使用中"), pal))
                                                    }),
                                            )
                                            .child(
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("i18n-pack-meta-{i}")),
                                                    meta_parts.join(" · "),
                                                    11.8,
                                                    FontWeight::MEDIUM,
                                                    pal.text_muted,
                                                )
                                                .w_full(),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .when(!is_active, |r| {
                                                r.child(
                                                    std_button(
                                                        SharedString::from(format!("i18n-use-{i}")),
                                                        i18n::tr_zh_str("启用此语言包"),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.lang = lang_pref_act.clone();
                                                        this.invoke_host_action_and_refresh(
                                                            "general.updateSettings",
                                                            json!({ "language": lang_pref_act }),
                                                            i18n::tr_zh_fmt_str("已切换界面语言为：{{name_act}}", &[("name_act", &format!("{}", name_act))]),
                                                            "general",
                                                            cx,
                                                        );
                                                    })),
                                                )
                                            })
                                            .child(
                                                sys_flat_trash_button(
                                                    SharedString::from(format!("i18n-rm-{i}")),
                                                    i18n::tr_zh_str("卸载自定义语言包"),
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_confirm_modal(
                                                        i18n::tr_zh_str("卸载自定义语言包"),
                                                        i18n::tr_zh_fmt_str("确定要卸载自定义语言包「{{name_del}} ({{pid_del}})」吗？", &[("name_del", &format!("{}", name_del)), ("pid_del", &format!("{}", pid_del))]),
                                                        i18n::tr_zh_str("确认卸载"),
                                                        true,
                                                        "i18n.removeCustomPack",
                                                        json!({ "id": pid_del }),
                                                        i18n::tr_zh_fmt_str("已卸载语言包：{{name_del}}", &[("name_del", &format!("{}", name_del))]),
                                                        "general",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    })
            })
    }

    fn render_cloud_backup_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let providers: [(&str, String); 3] = [
            ("folder", i18n::tr_zh_str("同步盘文件夹")),
            ("webdav", i18n::tr_zh_str("WebDAV 网盘")),
            ("s3", "S3 / R2 / OSS".to_string()),
        ];

        let meta_settings = self
            .ui_values
            .get("backup_meta")
            .and_then(|v| v.get("settings").or(Some(v)));
        let has_webdav_pass = meta_settings
            .and_then(|s| s.get("hasWebdavPassword"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let has_s3_secret = meta_settings
            .and_then(|s| s.get("hasS3SecretKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let has_enc_pass = meta_settings
            .and_then(|s| s.get("hasEncryptionPassphrase"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let last_backup_at = meta_settings
            .and_then(|s| s.get("lastBackupAtIso"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let status_subtitle = if let Some(st) = &self.backup_last_status {
            st.clone()
        } else if !last_backup_at.is_empty() {
            i18n::tr_zh_fmt_str("最近备份时间：{{last_backup_at}} · 支持同步盘 / WebDAV / S3 端到端 AES-256-GCM 加密", &[("last_backup_at", &format!("{}", last_backup_at))])
        } else {
            i18n::tr_zh_str("支持本地同步盘 / WebDAV / S3·R2·OSS，端到端 AES-256-GCM 加密")
        };

        let saved_secret_badge = |show: bool| {
            div().when(show, |el| {
                el.child(status_pill(pal.success, i18n::tr_zh_str("已加密保存，留空保持"), pal))
            })
        };

        let has_encrypted_snapshot = self.backup_snapshots.iter().any(|snap| {
            let fname = snap
                .get("fileName")
                .or_else(|| snap.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            snap.get("encrypted")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| fname.to_ascii_lowercase().ends_with(".enc"))
        });

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::tr_zh_str("三通道云端配置备份与加密同步")),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(status_subtitle),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().text_size(px(crate::typography::TYPE_CAPTION)).text_color(pal.text_secondary).child(i18n::tr_zh_str("启用云备份")))
                            .child(
                                Switch::new("bak-master-en")
                                    .checked(self.backup_enabled)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.backup_enabled = *checked;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // 三通道分段切换条
            .child(
                segmented_track(pal)
                    .w_full()
                    .flex_wrap()
                    .children(providers.into_iter().map(|(pid, lbl)| {
                        let active = self.backup_provider == pid;
                        let next_p = pid.to_string();
                        segmented_item(
                            SharedString::from(format!("bak-prov-{pid}")),
                            lbl,
                            active,
                            26.0,
                            pal,
                        )
                        .flex_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.backup_provider = next_p.clone();
                            cx.notify();
                        }))
                    })),
            )
            // 通道表单主体
            .child(match self.backup_provider.as_str() {
                "folder" => v_flex()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().flex_1().child(Input::new(self.lazy_input(super::LazyInputSlot::BackupFolder)).cleanable(true)))
                            .child(
                                std_button("bak-browse-dir", i18n::tr_zh_str("选择目录..."), BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("folder-open"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text =
                                                Some((i18n::tr_zh_str("独立预览模式无法打开目录选择器"), true));
                                            cx.notify();
                                            return;
                                        }
                                        let q = this.pending_action_results.clone();
                                        let dirty = this.async_dirty.clone();
                                        call_rpc("settings", "backup.browseDirectory", json!({}), move |v| {
                                            if let Ok(mut g) = q.lock() {
                                                g.push(("_backup_browse_folder".to_string(), v));
                                            }
                                            dirty.store(true, Ordering::Release);
                                        });
                                    })),
                            )
                            .child(
                                std_button("bak-open-local", i18n::tr_zh_str("打开目录"), BTN_H_STANDARD)
                                    .ghost()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let dir = this.lazy_input(super::LazyInputSlot::BackupFolder).read(cx).value().trim().to_string();
                                        if dir.is_empty() {
                                            this.toast_text =
                                                Some((i18n::tr_zh_str("请先选择或填写本地同步盘目录"), true));
                                            cx.notify();
                                            return;
                                        }
                                        this.invoke_host_action(
                                            "system.openFolder",
                                            json!({ "path": dir }),
                                            i18n::tr_zh_str("已打开本地备份文件夹"),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .when(!self.backup_detected_folders.is_empty(), |col| {
                        col.child(
                            h_dir()
                                .gap(px(6.0))
                                .flex_wrap()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("自动探测到的同步盘：")),
                                )
                                .children(self.backup_detected_folders.iter().enumerate().map(|(idx, f)| {
                                    let name = f
                                        .get("label")
                                        .or_else(|| f.get("name"))
                                        .and_then(Value::as_str)
                                        .map(str::to_string)
                                        .unwrap_or_else(|| i18n::tr_zh_str("同步盘"));
                                    let path = f.get("path").and_then(Value::as_str).unwrap_or("").to_string();
                                    std_button(
                                        SharedString::from(format!("bak-det-{idx}")),
                                        name.to_string(),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let p = path.clone();
                                        this.lazy_input(super::LazyInputSlot::BackupFolder).update(cx, |st, cx| st.set_value(p, window, cx));
                                        cx.notify();
                                    }))
                                })),
                        )
                    })
                    .into_any_element(),
                "webdav" => v_flex()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("WebDAV 服务器地址 (URL)")),
                            )
                            .child(Input::new(self.lazy_input(super::LazyInputSlot::BackupWebdavUrl)).cleanable(true)),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("用户名")),
                                    )
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::BackupWebdavUser)).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("应用专用凭证")),
                                            )
                                            .child(saved_secret_badge(has_webdav_pass)),
                                    )
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::BackupWebdavPass)).cleanable(true).mask_toggle()),
                            ),
                    )
                    .into_any_element(),
                _ => v_flex()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("Endpoint 端点地址")),
                                    )
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::BackupS3Endpoint)).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .w(if is_narrow { px(260.0) } else { px(180.0) })
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("Region 区域")),
                                    )
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::BackupS3Region)).cleanable(true)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("Bucket 存储桶")),
                                    )
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::BackupS3Bucket)).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("Prefix 对象前缀")),
                                    )
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::BackupS3Prefix)).cleanable(true)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("Access Key ID"),
                                    )
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::BackupS3Ak)).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child("Secret Access Key"),
                                            )
                                            .child(saved_secret_badge(has_s3_secret)),
                                    )
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::BackupS3Sk)).cleanable(true).mask_toggle()),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_BODY))
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("使用 Path-Style 路径寻址（MinIO / 自建对象存储建议开启）")),
                            )
                            .child(
                                Switch::new("bak-s3-pathstyle")
                                    .checked(self.backup_s3_path_style)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.backup_s3_path_style = *checked;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element(),
            })
            // 端到端加密、保留份数 (keepCount 1..100) 与退出自动备份
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(lucide_svg("archive", 14.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("快照保留份数")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("超出自动滚动清理最旧快照 (1–100)")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(
                                        std_button("bak-keep-dec", "-", BTN_H_COMPACT)
                                            .outline()
                                            .disabled(self.backup_keep_count <= 1)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.backup_keep_count = (this.backup_keep_count - 1).clamp(1, 100);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .min_w(px(56.0))
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_fmt_str("{{v1}} 份", &[("v1", &format!("{}", self.backup_keep_count.clamp(1, 100)))])),
                                    )
                                    .child(
                                        std_button("bak-keep-inc", "+", BTN_H_COMPACT)
                                            .outline()
                                            .disabled(self.backup_keep_count >= 100)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.backup_keep_count = (this.backup_keep_count + 1).clamp(1, 100);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("shield", 14.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("AES-256-GCM 端到端加密备份")),
                                    )
                                    .child(saved_secret_badge(self.backup_encrypt && has_enc_pass)),
                            )
                            .child(
                                h_dir()
                                    .gap(px(14.0))
                                    .items_center()
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("退出自动备份")),
                                            )
                                            .child(
                                                Switch::new("bak-auto-exit")
                                                    .checked(self.backup_auto_on_exit)
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        this.backup_auto_on_exit = *checked;
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("启用加密")),
                                            )
                                            .child(
                                                Switch::new("bak-encrypt-sw")
                                                    .checked(self.backup_encrypt)
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        this.backup_encrypt = *checked;
                                                        cx.notify();
                                                    })),
                                            ),
                                    ),
                            ),
                    )
                    .when(!self.backup_encrypt && has_encrypted_snapshot, |col| {
                        col.child(notice_banner(
                            "lock",
                            pal.warning,
                            i18n::tr_zh_str("恢复历史加密快照仍需验证口令"),
                            i18n::tr_zh_str("当前已关闭新备份的端到端加密开关，但云端存在历史 AES-256 加密快照；恢复时请在下方填写当时设置的解密口令（若本机已缓存口令可留空）。"),
                            pal,
                        ))
                    })
                    .when(self.backup_encrypt || has_encrypted_snapshot, |col| {
                        col.child(
                            v_flex()
                                .gap(px(4.0))
                                .when(!self.backup_encrypt && has_encrypted_snapshot, |inner| {
                                    inner.child(
                                        h_dir()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("历史加密快照解密口令")),
                                            )
                                            .child(saved_secret_badge(has_enc_pass)),
                                    )
                                })
                                .child(Input::new(self.lazy_input(super::LazyInputSlot::BackupPassphrase)).cleanable(true).mask_toggle()),
                        )
                    }),
            )
            // 操作按钮条（「立即备份」自动先保存草稿再触发备份）
            .child(
                h_dir()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(
                        std_button("bak-save-btn", i18n::tr_zh_str("保存备份配置"), BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("check"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let payload = this.build_backup_payload(cx);
                                this.invoke_host_action_and_refresh(
                                    "backup.saveSettings",
                                    payload,
                                    i18n::tr_zh_str("云端备份配置已保存"),
                                    "general",
                                    cx,
                                );
                                this.fetch_rpc_into("__backup_meta", "backup.getSettings", json!({}), cx);
                            })),
                    )
                    .child(
                        std_button("bak-test-btn", i18n::tr_zh_str("测试连接"), BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("globe"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let payload = this.build_backup_payload(cx);
                                this.invoke_host_action(
                                    "backup.testConnection",
                                    payload,
                                    i18n::tr_zh_str("云端备份通道连接测试成功"),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("bak-run-now-btn", i18n::tr_zh_str("立即备份"), BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("upload"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some((i18n::tr_zh_str("独立预览模式无法执行云端备份"), true));
                                    cx.notify();
                                    return;
                                }
                                let payload = this.build_backup_payload(cx);
                                this.toast_text = Some((i18n::tr_zh_str("正在保存草稿并执行云端快照备份..."), false));
                                this.fetch_rpc_into("__bak_save_then_run", "backup.saveSettings", payload, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        std_button("bak-list-snaps", i18n::tr_zh_str("拉取云端快照"), BTN_H_STANDARD)
                            .ghost()
                            .icon(t3k_btn_icon("history"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let payload = this.build_backup_payload(cx);
                                this.fetch_rpc_into("_backup_snapshots", "backup.listSnapshots", payload, cx);
                                this.toast_text = Some((i18n::tr_zh_str("正在拉取远端配置快照列表..."), false));
                                cx.notify();
                            })),
                    ),
            )
            // 已拉取的云端快照列表（带 AES-256 徽章、文件大小与二次确认恢复）
            .when(!self.backup_snapshots.is_empty(), |col| {
                col.child(
                    v_flex()
                        .pt(px(4.0))
                        .child(flat_divider(pal))
                        .child(
                            div()
                                .py(px(8.0))
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_fmt_str("可用云端快照 ({{count}})", &[("count", &format!("{}", self.backup_snapshots.len()))])),
                        )
                        .children(self.backup_snapshots.iter().enumerate().map(|(i, snap)| {
                            let sid = snap
                                .get("id")
                                .or_else(|| snap.get("snapshotId"))
                                .or_else(|| snap.get("fileName"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let file_name = snap
                                .get("fileName")
                                .or_else(|| snap.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or(&sid)
                                .to_string();
                            let mod_time = snap
                                .get("modifiedAtIso")
                                .or_else(|| snap.get("createdAt"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let size_bytes = snap
                                .get("sizeBytes")
                                .or_else(|| snap.get("size"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            let encrypted = snap
                                .get("encrypted")
                                .and_then(Value::as_bool)
                                .unwrap_or_else(|| file_name.to_ascii_lowercase().ends_with(".enc"));

                            let title = if !mod_time.is_empty() && !file_name.is_empty() && file_name != mod_time {
                                format!("{file_name} · {mod_time}")
                            } else if !file_name.is_empty() {
                                file_name.clone()
                            } else {
                                mod_time.clone()
                            };
                            let sid_btn = sid.clone();
                            let title_cfm = title.clone();

                            h_dir()
                                .min_h(px(38.0))
                                .px(px(6.0))
                                .py(px(4.0))
                                .rounded(px(R_CONTROL))
                                .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(lucide_svg("archive", 14.0).flex_shrink_0().text_color(pal.text_muted))
                                        .child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!("bak-snap-title-{i}")),
                                                title,
                                                12.4,
                                                FontWeight::MEDIUM,
                                                pal.text_primary,
                                            )
                                            .flex_1(),
                                        )
                                        .when(encrypted, |r| r.child(status_pill(pal.accent, "AES-256", pal)))
                                        .when(size_bytes > 0, |r| {
                                            r.child(status_pill(pal.text_muted, format_bytes_human(size_bytes), pal))
                                        }),
                                )
                                .child(
                                    std_button(
                                        SharedString::from(format!("bak-restore-{i}")),
                                        i18n::tr_zh_str("恢复此快照"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let pass = this.lazy_input(super::LazyInputSlot::BackupPassphrase).read(cx).value().to_string();
                                        let enc_note = if encrypted && pass.is_empty() && !has_enc_pass {
                                            i18n::tr_zh_str("（该快照为 AES-256 加密快照，如尚未输入解密口令请先填写后再恢复）")
                                        } else {
                                            String::new()
                                        };
                                        this.open_confirm_modal(
                                            i18n::tr_zh_str("确认恢复云端配置快照"),
                                            i18n::tr_zh_fmt_str("将使用快照「{{title_cfm}}」覆盖本机当前配置（快捷键、手势、短语、分屏与模块设置）。恢复前建议先备份当前状态，是否继续？{{enc_note}}", &[("title_cfm", &format!("{}", title_cfm)), ("enc_note", &format!("{}", enc_note))]),
                                            i18n::tr_zh_str("确认覆盖恢复"),
                                            true,
                                            "backup.restoreSnapshot",
                                            json!({ "snapshotId": sid_btn, "passphrase": pass }),
                                            i18n::tr_zh_str("已从云端快照恢复配置"),
                                            "general",
                                            cx,
                                        );
                                    })),
                                )
                        })),
                )
            })
    }

    fn build_backup_payload(&self, cx: &Context<Self>) -> Value {
        use super::LazyInputSlot as S;
        json!({
            "enabled": self.backup_enabled,
            "provider": self.backup_provider,
            "autoBackupOnExit": self.backup_auto_on_exit,
            "keepCount": self.backup_keep_count.clamp(1, 100),
            "encryptionEnabled": self.backup_encrypt,
            "folderPath": self.lazy_input_value(S::BackupFolder, cx).trim().to_string(),
            "webdavUrl": self.lazy_input_value(S::BackupWebdavUrl, cx).trim().to_string(),
            "webdavUsername": self.lazy_input_value(S::BackupWebdavUser, cx).trim().to_string(),
            "webdavPassword": self.lazy_input_value(S::BackupWebdavPass, cx),
            "s3Endpoint": self.lazy_input_value(S::BackupS3Endpoint, cx).trim().to_string(),
            "s3Region": self.lazy_input_value(S::BackupS3Region, cx).trim().to_string(),
            "s3Bucket": self.lazy_input_value(S::BackupS3Bucket, cx).trim().to_string(),
            "s3Prefix": self.lazy_input_value(S::BackupS3Prefix, cx).trim().to_string(),
            "s3AccessKeyId": self.lazy_input_value(S::BackupS3Ak, cx).trim().to_string(),
            "s3SecretKey": self.lazy_input_value(S::BackupS3Sk, cx),
            "s3ForcePathStyle": self.backup_s3_path_style,
            "encryptionPassphrase": self.lazy_input_value(S::BackupPassphrase, cx),
        })
    }

    /// 可视化重构「隐私与数据透明 — 3 槽脱钩心跳预览卡」（彻底消灭原始 JSON！）
    fn render_privacy_transparency_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = &self.privacy_ping_preview;
        let has_live_preview = p.as_object().map(|o| !o.is_empty()).unwrap_or(false);

        let check_updates_enabled = p
            .get("checkUpdatesEnabled")
            .and_then(Value::as_bool)
            .or_else(|| {
                self.domains
                    .get("general")
                    .and_then(|g| g.get("checkUpdates"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(true);
        let anonymous_ping_enabled = p
            .get("anonymousPingEnabled")
            .or_else(|| p.get("telemetryEnabled"))
            .or_else(|| p.get("enabled"))
            .and_then(Value::as_bool)
            .or_else(|| {
                self.domains
                    .get("general")
                    .and_then(|g| g.get("anonymousUpdatePing").or_else(|| g.get("anonymousTelemetry")))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(true);

        // 优先兼容后端 slots 为 JSON Object `{ "latest": ..., "env": ..., "mod": ... }`，并兜底 Array 与顶层字段
        let slot_val = |idx: usize, keys: &[&str]| -> Option<&Value> {
            if let Some(slots_obj) = p.get("slots").and_then(Value::as_object) {
                for k in keys {
                    if let Some(v) = slots_obj.get(*k) {
                        return Some(v);
                    }
                }
            }
            if let Some(slots_arr) = p.get("slots").and_then(Value::as_array) {
                if let Some(v) = slots_arr.get(idx) {
                    return Some(v);
                }
            }
            for k in keys {
                if let Some(v) = p.get(*k) {
                    return Some(v);
                }
            }
            None
        };

        let s1 = slot_val(0, &["latest", "updateCheck", "slot1"]);
        let s2 = slot_val(1, &["env", "envPing", "environment", "slot2"]);
        let s3 = slot_val(2, &["mod", "modulePing", "modules", "slot3"]);

        let s1_active = s1
            .and_then(|o| o.get("active").and_then(Value::as_bool))
            .unwrap_or(check_updates_enabled);
        let s1_param_free = s1
            .and_then(|o| o.get("parameterFree").and_then(Value::as_bool))
            .unwrap_or(!anonymous_ping_enabled);
        let s2_active = s2
            .and_then(|o| o.get("active").and_then(Value::as_bool))
            .unwrap_or(check_updates_enabled && anonymous_ping_enabled);
        let s3_active = s3
            .and_then(|o| o.get("active").and_then(Value::as_bool))
            .unwrap_or(check_updates_enabled && anonymous_ping_enabled);

        let format_slot_url = |v: Option<&Value>, active: bool, inactive_msg: &str| -> String {
            if !active {
                return inactive_msg.to_string();
            }
            if let Some(raw) = v
                .and_then(|o| o.get("url").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if raw.starts_with("GET ") || raw.starts_with("POST ") {
                    return raw.to_string();
                }
                return format!("GET {raw}");
            }
            if has_live_preview {
                return inactive_msg.to_string();
            }
            i18n::tr_zh_str("等待联机读取本机真实预览载荷")
        };

        let s1_url = format_slot_url(s1, s1_active, &i18n::tr_zh_str("自动检查更新已关闭（零外联请求）"));
        let s2_url = format_slot_url(s2, s2_active, &i18n::tr_zh_str("已静默关闭（零外联请求）"));
        let s3_url = format_slot_url(s3, s3_active, &i18n::tr_zh_str("已静默关闭（零外联请求）"));

        let mut s1_chips: Vec<String> = Vec::new();
        if !s1_active {
            s1_chips.push(i18n::tr_zh_str("已停用 · 0 请求"));
        } else if s1_param_free {
            s1_chips.push(i18n::tr_zh_str("无参数纯拉取"));
            s1_chips.push(i18n::tr_zh_str("零个人字段"));
        } else {
            s1_chips.push(i18n::tr_zh_str("只读版本核对"));
            if s1.and_then(|o| o.get("sentDay").and_then(Value::as_bool)).unwrap_or(false) {
                s1_chips.push(i18n::tr_zh_str("今日已计"));
            }
            if s1.and_then(|o| o.get("sentMonth").and_then(Value::as_bool)).unwrap_or(false) {
                s1_chips.push(i18n::tr_zh_str("本月已计"));
            }
        }

        let s2_sent_month = s2
            .and_then(|o| o.get("sentThisMonth").and_then(Value::as_bool))
            .unwrap_or(false);
        let s2_fields: Vec<String> = if !s2_active {
            vec![i18n::tr_zh_str("已停用 · 0 请求")]
        } else {
            s2.and_then(|o| o.get("fields").or_else(|| o.get("params")).and_then(Value::as_object))
                .map(|obj| {
                    obj.iter()
                        .take(8)
                        .map(|(k, v)| {
                            let vs = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
                            format!("{k}={vs}")
                        })
                        .collect()
                })
                .unwrap_or_default()
        };

        let s3_counted = s3
            .and_then(|o| {
                o.get("sentThisMonth")
                    .or_else(|| o.get("alreadyCountedThisMonth"))
                    .or_else(|| o.get("countedThisMonth"))
                    .or_else(|| o.get("counted"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(false);
        let s3_waiting = s3
            .and_then(|o| o.get("waitingSteadyState").and_then(Value::as_bool))
            .or_else(|| p.get("steadyStateReady").and_then(Value::as_bool).map(|r| !r))
            .unwrap_or(false);
        let s3_ready_hours = s3
            .and_then(|o| o.get("remainingHours").or_else(|| o.get("hoursRemaining")).and_then(Value::as_f64))
            .or_else(|| p.get("steadyStateRemainingHours").and_then(Value::as_f64));
        let s3_status_text = if !check_updates_enabled {
            i18n::tr_zh_str("自动更新检查已关闭，本月零外联请求")
        } else if !anonymous_ping_enabled || !s3_active {
            i18n::tr_zh_str("匿名心跳已关闭，本月不会发送模块分布统计")
        } else if s3_counted {
            i18n::tr_zh_str("本月已完成一次匿名汇总，本周期不再重复上报")
        } else if s3_waiting {
            if let Some(rem) = s3_ready_hours.filter(|r| *r > 0.05) {
                i18n::tr_zh_fmt_str("72 小时稳态门限蓄积中（还需约 {{rem}} 小时）", &[("rem", &format!("{:.0}", rem))])
            } else {
                i18n::tr_zh_str("72 小时稳态门限蓄积中，达标后每月仅汇总一次")
            }
        } else {
            i18n::tr_zh_str("已达 72 小时稳态门限，仅按月匿名汇总一次启用模块")
        };

        let mut s3_mods: Vec<String> = Vec::new();
        if !s3_active {
            s3_mods.push(i18n::tr_zh_str("已停用 · 0 请求"));
        } else if let Some(s3_obj) = s3 {
            if let Some(arr) = s3_obj
                .get("enabledModules")
                .or_else(|| s3_obj.get("modules"))
                .and_then(Value::as_array)
            {
                for item in arr.iter().filter_map(Value::as_str).take(8) {
                    s3_mods.push(item.to_string());
                }
            } else if let Some(fields_obj) = s3_obj.get("fields").and_then(Value::as_object) {
                if let Some(f_str) = fields_obj.get("f").and_then(Value::as_str) {
                    for tok in f_str.split(',').map(str::trim).filter(|s| !s.is_empty()).take(6) {
                        s3_mods.push(tok.to_string());
                    }
                }
                if let Some(ocr) = fields_obj.get("ocr").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    s3_mods.push(format!("ocr={ocr}"));
                }
                if let Some(idx) = fields_obj.get("idx").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    s3_mods.push(format!("idx={idx}"));
                }
            }
        }

        let render_slot_card = |slot_id: &'static str,
                                badge: String,
                                title: String,
                                desc: String,
                                url: String,
                                chips: Vec<String>,
                                accent_col: Hsla,
                                active: bool| {
            v_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .p(px(12.0))
                .rounded(px(R_CARD))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_hairline)
                .when(!active, |el| el.opacity(0.75))
                .gap(px(7.0))
                .child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            truncated_text_with_tooltip(
                                SharedString::from(format!("priv-slot-title-{slot_id}")),
                                title,
                                12.8,
                                FontWeight::SEMIBOLD,
                                pal.text_primary,
                            )
                            .flex_1(),
                        )
                        .child(status_pill(accent_col, badge, pal)),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .text_color(pal.text_muted)
                        .child(desc),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(R_CHIP))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .child(
                            truncated_text_with_tooltip(
                                SharedString::from(format!("priv-slot-url-{slot_id}")),
                                if url.starts_with("GET ") || url.starts_with("POST ") {
                                    ltr_isolate(&url).to_string()
                                } else {
                                    url
                                },
                                11.8,
                                FontWeight::MEDIUM,
                                if active { pal.text_secondary } else { pal.text_muted },
                            )
                            .w_full()
                            .font_family(cached_mono_font_family()),
                        ),
                )
                .when(!chips.is_empty(), |c| {
                    c.child(h_dir().gap(px(4.0)).flex_wrap().children(chips.into_iter().map(|ch| {
                        div()
                            .px(px(6.5))
                            .py(px(1.5))
                            .rounded(px(R_CHIP))
                            .bg(pal.control_track)
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(ch)
                    })))
                })
        };

        let redlines = [
            i18n::tr_zh_str("零设备 ID / 硬件序列号"),
            i18n::tr_zh_str("零剪贴板与屏幕截图内容"),
            i18n::tr_zh_str("零搜索关键词与本地文件名"),
            i18n::tr_zh_str("零第三方追踪 SDK 与 Cookie"),
            i18n::tr_zh_str("3 槽物理脱钩不可交叉关联"),
            i18n::tr_zh_str("100% 开源可审计且可随时关闭"),
        ];

        let (header_badge_col, header_badge_lbl) = if !check_updates_enabled {
            (pal.success, i18n::tr_zh_str("离线零请求保护"))
        } else if !anonymous_ping_enabled {
            (pal.success, i18n::tr_zh_str("匿名心跳已关闭"))
        } else {
            (pal.success, i18n::tr_zh_str("3 槽透明运行中"))
        };

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(lucide_svg("shield", 15.0).text_color(pal.success))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("隐私与数据透明 · 3 槽脱钩心跳预览")),
                                    )
                                    .child(status_pill(header_badge_col, header_badge_lbl, pal)),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("全部对外网络载荷完全透明公开，3 条无状态短请求彼此隔离，无法追踪任何个人身份")),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("priv-refresh", i18n::tr_zh_str("刷新预览"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into(
                                            "_privacy_ping",
                                            "general.getPrivacyPingPreview",
                                            json!({}),
                                            cx,
                                        );
                                        this.toast_text = Some((i18n::tr_zh_str("已刷新 3 槽脱钩心跳透明预览"), false));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("priv-open-stats", i18n::tr_zh_str("查看公开实时统计"), BTN_H_COMPACT)
                                    .ghost()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.openUrl",
                                            json!({ "url": "https://tools3000.org/stats.html" }),
                                            i18n::tr_zh_str("已在浏览器打开公开实时统计看板"),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 离线零请求 / 匿名心跳关闭保护状态横幅
            .when(!check_updates_enabled, |col| {
                col.child(notice_banner(
                    "shield-check",
                    pal.success,
                    i18n::tr_zh_str("离线零请求保护已生效"),
                    i18n::tr_zh_str("自动检查更新已关闭，Tools3000 后台 100% 零对外网络请求，下方全部 3 槽均处于静默停用状态。"),
                    pal,
                ))
            })
            .when(check_updates_enabled && !anonymous_ping_enabled, |col| {
                col.child(notice_banner(
                    "shield-check",
                    pal.success,
                    i18n::tr_zh_str("离线零统计保护已生效（匿名心跳已关闭）"),
                    i18n::tr_zh_str("Slot 2（环境脉搏）与 Slot 3（模块洞察）已彻底关闭并保持零请求；仅 Slot 1 在检查更新时发起无参数纯版本拉取。"),
                    pal,
                ))
            })
            // 3 槽脱钩透明卡片（3 槽 URL 全部接入 truncated_text_with_tooltip 防截断）
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row_dir())
                    .gap(px(10.0))
                    .child(render_slot_card(
                        "latest",
                        if !s1_active {
                            i18n::tr_zh_str("已关闭")
                        } else if s1_param_free {
                            i18n::tr_zh_str("无参数")
                        } else {
                            "Slot 1".to_string()
                        },
                        i18n::tr_zh_str("版本更新检查 (/v1/latest)"),
                        if !s1_active {
                            i18n::tr_zh_str("自动检查更新已关闭，本槽不会发起任何网络请求。")
                        } else if s1_param_free {
                            i18n::tr_zh_str("仅拉取公开发行版本号与校验信息，不携带任何统计查询参数或用户标识。")
                        } else {
                            i18n::tr_zh_str("检查更新时拉取发行版本信息，配合本地日/周/月标记防重复计数，零设备 ID。")
                        },
                        s1_url,
                        s1_chips,
                        if s1_active { pal.accent } else { pal.text_muted },
                        s1_active,
                    ))
                    .child(render_slot_card(
                        "env",
                        if !s2_active {
                            i18n::tr_zh_str("已关闭")
                        } else if s2_sent_month {
                            i18n::tr_zh_str("本月已计")
                        } else {
                            "Slot 2".to_string()
                        },
                        i18n::tr_zh_str("运行环境脉搏 (/v1/env)"),
                        if !s2_active {
                            i18n::tr_zh_str("匿名心跳或更新检查已关闭，本槽保持零外联请求。")
                        } else {
                            i18n::tr_zh_str("仅按月上报粗粒度系统版本、屏幕与内存分桶，用于决策 x64/ARM64 与低内存优化重心。")
                        },
                        s2_url,
                        s2_fields,
                        if s2_active { pal.success } else { pal.text_muted },
                        s2_active,
                    ))
                    .child(render_slot_card(
                        "mod",
                        if !s3_active {
                            i18n::tr_zh_str("已关闭")
                        } else if s3_counted {
                            i18n::tr_zh_str("本月已计")
                        } else {
                            "Slot 3".to_string()
                        },
                        i18n::tr_zh_str("模块洞察 (/v1/mod)"),
                        s3_status_text,
                        s3_url,
                        s3_mods,
                        if !s3_active {
                            pal.text_muted
                        } else if s3_counted {
                            pal.success
                        } else {
                            pal.warning
                        },
                        s3_active,
                    )),
            )
            // 6 条隐私红线芯片条
            .child(
                h_dir()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(redlines.into_iter().map(|line| {
                        h_dir()
                            .px(px(8.0))
                            .py(px(3.5))
                            .rounded(px(R_CHIP))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(5.0))
                            .items_center()
                            .child(lucide_svg("check", 11.5).text_color(pal.success))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(line),
                            )
                    })),
            )
    }

    pub(super) fn render_global_exclusions_card(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("全局免打扰排除应用名单")),
                                    )
                                    .child(status_pill(
                                        pal.text_muted,
                                        i18n::tr_zh_fmt_str("{{count}} 个进程", &[("count", &format!("{}", self.global_exclusions.len()))]),
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("当以下进程位于前台时，自动静默全局热键与输入钩子（支持逗号 / 分号批量添加）")),
                            ),
                    )
                    .child(
                        std_button("pick-global-excl", i18n::tr_zh_str("从屏幕抓取 / 选择应用"), BTN_H_COMPACT)
                            .outline()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("crosshair"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_window_picker_modal(
                                    "global_excl",
                                    i18n::tr_zh_str("选择全局免打扰排除进程"),
                                    cx,
                                );
                            })),
                    ),
            )
            .child(self.render_global_exclusions_body(pal, false, cx))
    }

    /// 供「常规设置」与「快捷键一览」共同复用的全局排除编辑体，杜绝双层套娃卡片
    fn render_global_exclusions_body(
        &self,
        pal: GpuiPalette,
        show_inline_desc: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap(px(10.0))
            .when(show_inline_desc, |col| {
                col.child(
                    h_dir()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_str("当以下进程位于前台时，自动静默全局热键与输入钩子（支持逗号 / 分号批量添加）")),
                        )
                        .child(
                            std_button("pick-global-excl-inline", i18n::tr_zh_str("从屏幕抓取 / 选择应用"), BTN_H_COMPACT)
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("crosshair"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_window_picker_modal(
                                        "global_excl",
                                        i18n::tr_zh_str("选择全局免打扰排除进程"),
                                        cx,
                                    );
                                })),
                        ),
                )
            })
            .child(
                h_dir()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::GlobalExcl)).cleanable(true)))
                    .child(
                        std_button("add-global-excl", i18n::tr_zh_str("添加排除进程"), BTN_H_STANDARD)
                            .outline()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("plus"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let raw = this.lazy_input(super::LazyInputSlot::GlobalExcl).read(cx).value().to_string();
                                let tokens: Vec<String> = raw
                                    .split(|c| c == ',' || c == ';' || c == '，' || c == '；' || c == '\n')
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(String::from)
                                    .collect();
                                if tokens.is_empty() {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("请先输入要排除的进程名（支持逗号/分号批量输入，如 cs2.exe, valorant.exe）"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let mut added = 0usize;
                                for proc_name in tokens {
                                    if !this
                                        .global_exclusions
                                        .iter()
                                        .any(|p| p.eq_ignore_ascii_case(&proc_name))
                                    {
                                        this.global_exclusions.push(proc_name);
                                        added += 1;
                                    }
                                }
                                let next_list = this.global_exclusions.clone();
                                this.lazy_input(super::LazyInputSlot::GlobalExcl).update(cx, |s, cx| s.set_value("", window, cx));
                                this.invoke_host_action(
                                    "hotkey.setGlobalExclusions",
                                    json!({ "apps": next_list }),
                                    if added > 0 {
                                        i18n::tr_zh_fmt_str("已批量新增 {{added}} 个全局排除进程", &[("added", &format!("{}", added))])
                                    } else {
                                        i18n::tr_zh_str("所输入进程已在全局排除名单中")
                                    },
                                    cx,
                                );
                                cx.notify();
                            })),
                    ),
            )
            .child(if self.global_exclusions.is_empty() {
                div()
                    .text_size(px(crate::typography::TYPE_CAPTION))
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh_str("暂无全局排除进程，可手动输入或点击从运行窗口 / 22 款常用软件预设中一键点选。"))
                    .into_any_element()
            } else {
                h_dir()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(self.global_exclusions.iter().enumerate().map(|(i, proc_name)| {
                        let p_rm = proc_name.clone();
                        h_dir()
                            .h(px(26.0))
                            .max_w(px(240.0))
                            .px(px(9.0))
                            .rounded(px(R_CHIP))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(6.0))
                            .items_center()
                            .child(app_icon_badge(
                                get_cached_process_icon(proc_name),
                                "shield",
                                14.0,
                                pal.text_muted,
                            ))
                            .child(
                                truncated_text_with_tooltip(
                                    SharedString::from(format!("gexcl-name-{i}")),
                                    proc_name.clone(),
                                    12.0,
                                    FontWeight::MEDIUM,
                                    pal.text_primary,
                                )
                                .font_family(cached_mono_font_family()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("rm-gexcl-{i}")))
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .text_color(pal.text_muted)
                                    .hover(move |s| s.text_color(pal.danger))
                                    .child(lucide_svg("x", 11.5).text_color(pal.text_muted))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.global_exclusions.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                        let next = this.global_exclusions.clone();
                                        this.invoke_host_action(
                                            "hotkey.setGlobalExclusions",
                                            json!({ "apps": next }),
                                            i18n::tr_zh_fmt_str("已移出全局排除名单：{{p_rm}}", &[("p_rm", &format!("{}", p_rm))]),
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                            )
                    }))
                    .into_any_element()
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 模块管理工作台 (plugins) — 真实 5 态 + 动态外部扩展 + 搜索 + 权限元数据抽屉
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_plugins_page(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let search_inp = self.get_or_create_input(
            "plg-search",
            &i18n::tr_zh_str("搜索模块名称、功能描述、权限或扩展 ID..."),
            window,
            cx,
        );
        let query = search_inp.read(cx).value().trim().to_ascii_lowercase();

        // 建立后端 plugins_catalog 规范化索引
        let mut catalog_by_norm: HashMap<String, Value> = HashMap::new();
        for item in &self.plugins_catalog {
            if let Some(raw_id) = item.get("id").and_then(Value::as_str) {
                catalog_by_norm.insert(normalize_plugin_id(raw_id), item.clone());
            }
        }

        let builtin_ids: HashSet<&'static str> = BUILTIN_MODULES.iter().map(|m| m.id).collect();

        // 统一 5 态模块模型（兼容内置 15 项 + 任意动态外部扩展）
        struct ResolvedPluginRow {
            norm_id: String,
            rpc_id: String,
            domain: &'static str,
            name: String,
            desc: String,
            icon: &'static str,
            page_id: Option<&'static str>,
            related_pages: &'static [(&'static str, &'static str)],
            enabled: bool,
            /// "running" | "disabled" | "pendingRestart" | "failed" | "unavailable"
            state: &'static str,
            error_msg: String,
            file_name: String,
            version: String,
            abi_version: String,
            capabilities: Vec<String>,
            permissions: Vec<String>,
            is_external: bool,
        }

        let extract_row_meta = |norm_id: String,
                                fallback_rpc_id: String,
                                domain: &'static str,
                                fallback_name: &str,
                                fallback_desc: &str,
                                icon: &'static str,
                                page_id: Option<&'static str>,
                                related_pages: &'static [(&'static str, &'static str)],
                                is_external: bool,
                                raw: Option<&Value>,
                                active_set: &HashSet<String>|
         -> ResolvedPluginRow {
            let rpc_id = raw
                .and_then(|v| v.get("id").and_then(Value::as_str))
                .map(String::from)
                .unwrap_or(fallback_rpc_id);
            let enabled = raw
                .and_then(|v| v.get("enabled").and_then(Value::as_bool))
                .unwrap_or_else(|| active_set.contains(&norm_id));
            let available = raw
                .and_then(|v| v.get("available").and_then(Value::as_bool))
                .unwrap_or(true);
            let restart_req = raw
                .and_then(|v| v.get("restartRequired").and_then(Value::as_bool))
                .unwrap_or(false);
            let error_msg = raw
                .and_then(|v| v.get("error").or_else(|| v.get("lastError")).and_then(Value::as_str))
                .unwrap_or("")
                .trim()
                .to_string();
            let raw_status = raw
                .and_then(|v| v.get("status").or_else(|| v.get("state")).and_then(Value::as_str))
                .unwrap_or("");
            let state = if !available || raw_status.eq_ignore_ascii_case("unavailable") {
                "unavailable"
            } else if raw_status.eq_ignore_ascii_case("failed")
                || raw_status.eq_ignore_ascii_case("error")
                || !error_msg.is_empty()
            {
                "failed"
            } else if restart_req || raw_status.eq_ignore_ascii_case("pendingRestart") {
                "pendingRestart"
            } else if enabled {
                "running"
            } else {
                "disabled"
            };

            let name = if is_external {
                raw.and_then(|v| v.get("displayName").or_else(|| v.get("name")).and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(fallback_name)
                    .to_string()
            } else {
                fallback_name.to_string()
            };
            let desc = if is_external {
                raw.and_then(|v| v.get("description").and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(fallback_desc)
                    .to_string()
            } else {
                fallback_desc.to_string()
            };
            let file_name = raw
                .and_then(|v| v.get("fileName").or_else(|| v.get("dllName")).and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let version = raw
                .and_then(|v| v.get("version").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let abi_version = raw
                .and_then(|v| v.get("abiVersion"))
                .map(|a| a.as_str().map(String::from).unwrap_or_else(|| a.to_string()))
                .unwrap_or_default();
            let read_str_list = |key: &str| -> Vec<String> {
                raw.and_then(|v| v.get(key).and_then(Value::as_array))
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default()
            };

            ResolvedPluginRow {
                norm_id,
                rpc_id,
                domain,
                name,
                desc,
                icon,
                page_id,
                related_pages,
                enabled,
                state,
                error_msg,
                file_name,
                version,
                abi_version,
                capabilities: read_str_list("capabilities"),
                permissions: read_str_list("permissions"),
                is_external,
            }
        };

        let mut all_rows: Vec<ResolvedPluginRow> = Vec::new();
        for spec in BUILTIN_MODULES {
            let raw = catalog_by_norm.get(spec.id);
            all_rows.push(extract_row_meta(
                spec.id.to_string(),
                spec.id.to_string(),
                spec.domain,
                &i18n::tr_zh_str(spec.name_zh),
                &i18n::tr_zh_str(spec.desc_zh),
                spec.icon,
                spec.page_id,
                spec.related_pages,
                false,
                raw,
                &self.active_plugins,
            ));
        }

        // 动态收集所有外部扩展（绝不丢弃非内置扩展！）
        let mut ext_ids: Vec<String> = catalog_by_norm
            .keys()
            .filter(|k| !builtin_ids.contains(k.as_str()))
            .cloned()
            .collect();
        ext_ids.sort();
        for ext_norm in ext_ids {
            if let Some(raw) = catalog_by_norm.get(&ext_norm) {
                let raw_id = raw.get("id").and_then(Value::as_str).unwrap_or(&ext_norm).to_string();
                all_rows.push(extract_row_meta(
                    ext_norm.clone(),
                    raw_id.clone(),
                    "external",
                    &raw_id,
                    &i18n::tr_zh_str("外部加载的第三方扩展模块"),
                    "boxes",
                    None,
                    &[],
                    true,
                    Some(raw),
                    &self.active_plugins,
                ));
            }
        }

        let total_count = all_rows.len();
        let enabled_count = all_rows.iter().filter(|r| r.enabled).count();
        let disabled_count = total_count.saturating_sub(enabled_count);
        let any_pending_restart = self.plugins_restart_required
            || all_rows.iter().any(|r| r.state == "pendingRestart");

        // QuickLook 真实 4 款第三方文件管理器适配芯片
        let ql_adapters: [(&str, String); 4] = [
            ("totalCommander", "Total Commander".to_string()),
            ("coodesker", i18n::tr_zh_str("酷呆桌面 (Coodesker)")),
            ("oneCommander", "OneCommander".to_string()),
            ("arke", "Arke".to_string()),
        ];

        let mut domains: Vec<(&'static str, String)> = vec![
            ("capture", i18n::tr_zh_str("效率捕捉与识字")),
            ("input", i18n::tr_zh_str("输入、手势与窗口掌控")),
            ("files", i18n::tr_zh_str("全盘检索与文件增强")),
            ("present", i18n::tr_zh_str("演示呈现与远程护航")),
        ];
        if all_rows.iter().any(|r| r.is_external) {
            domains.push(("external", i18n::tr_zh_str("外部扩展")));
        }

        let mut root = v_flex()
            .gap(px(14.0))
            // 顶部实时搜索 + 3 态真实计数筛选
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w(px(220.0))
                            .max_w(px(360.0))
                            .gap(px(6.0))
                            .items_center()
                            .child(div().flex_1().child(Input::new(&search_inp).cleanable(true))),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item(
                                            "plg-flt-all",
                                            i18n::tr_zh_fmt_str("全部 ({{count}})", &[("count", &format!("{}", total_count))]),
                                            self.plugins_filter == "all",
                                            26.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.plugins_filter = "all";
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            "plg-flt-en",
                                            i18n::tr_zh_fmt_str("已启用 ({{enabled_count}})", &[("enabled_count", &format!("{}", enabled_count))]),
                                            self.plugins_filter == "enabled",
                                            26.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.plugins_filter = "enabled";
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            "plg-flt-dis",
                                            i18n::tr_zh_fmt_str("已停用 ({{count}})", &[("count", &format!("{}", disabled_count))]),
                                            self.plugins_filter == "disabled",
                                            26.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.plugins_filter = "disabled";
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .child(
                                std_button("plg-refresh", i18n::tr_zh_str("刷新目录"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_domain_for_page("plugins", cx);
                                        this.toast_text = Some((i18n::tr_zh_str("已重新拉取模块与扩展运行状态"), false));
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // 待重启提示条
            .when(any_pending_restart, |col| {
                col.child(
                    h_dir()
                        .w_full()
                        .px(px(14.0))
                        .py(px(10.0))
                        .rounded(px(R_CARD))
                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x22 } else { 0x16 }))
                        .border_1()
                        .border_color(hex_alpha(0xF59E0B, 0x70))
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .gap(px(8.0))
                                .items_center()
                                .child(lucide_svg("circle-alert", 15.0).text_color(pal.warning))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(i18n::tr_zh_str("部分底层模块启停变更将在重启 Tools3000 后完全释放或挂载。")),
                                ),
                        )
                        .child(
                            std_button("plg-restart-now", i18n::tr_zh_str("立即重启 Tools3000"), BTN_H_COMPACT)
                                .primary()
                                .icon(t3k_btn_icon("power"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "app.restart",
                                        json!({}),
                                        i18n::tr_zh_str("正在重启 Tools3000 以应用模块变更..."),
                                        cx,
                                    );
                                })),
                        ),
                )
            });

        let show_tech_meta = !matches!(self.view_mode, SettingsViewMode::Simple);

        let mut matched_any = false;
        for (dom_id, dom_title) in domains {
            let rows: Vec<&ResolvedPluginRow> = all_rows
                .iter()
                .filter(|r| r.domain == dom_id)
                .filter(|r| match self.plugins_filter {
                    "enabled" => r.enabled,
                    "disabled" => !r.enabled,
                    _ => true,
                })
                .filter(|r| {
                    if query.is_empty() {
                        return true;
                    }
                    r.name.to_ascii_lowercase().contains(&query)
                        || r.desc.to_ascii_lowercase().contains(&query)
                        || r.norm_id.to_ascii_lowercase().contains(&query)
                        || r.rpc_id.to_ascii_lowercase().contains(&query)
                        || r.file_name.to_ascii_lowercase().contains(&query)
                        || r.permissions
                            .iter()
                            .any(|p| p.to_ascii_lowercase().contains(&query))
                        || r.capabilities
                            .iter()
                            .any(|c| c.to_ascii_lowercase().contains(&query))
                        || r.related_pages.iter().any(|(pid, lbl)| {
                            pid.to_ascii_lowercase().contains(&query)
                                || lbl.to_ascii_lowercase().contains(&query)
                        })
                })
                .collect();
            if rows.is_empty() {
                continue;
            }
            matched_any = true;

            root = root
                .child(section_heading(format!("{dom_title} ({})", rows.len()), pal).text_start_dir())
                .child(
                    elevated_card(pal)
                        .overflow_hidden()
                        .children(rows.into_iter().enumerate().map(|(idx, row)| {
                            let norm_id = row.norm_id.clone();
                            let rpc_id = row.rpc_id.clone();
                            let name_for_toast = row.name.clone();
                            let name_for_cfg_tip = row.name.clone();
                            let row_enabled = row.enabled;
                            let meta_key = format!("plg_meta:{}", row.norm_id);
                            let meta_open = self.ui_flags.get(&meta_key).copied().unwrap_or(false);
                            let has_meta = !row.file_name.is_empty()
                                || !row.version.is_empty()
                                || !row.abi_version.is_empty()
                                || !row.capabilities.is_empty()
                                || !row.permissions.is_empty()
                                || row.is_external;

                            let (st_label, st_col) = match row.state {
                                "running" => (i18n::tr_zh_str("运行中"), pal.success),
                                "pendingRestart" => (i18n::tr_zh_str("待重启生效"), pal.warning),
                                "failed" => (i18n::tr_zh_str("加载失败"), pal.danger),
                                "unavailable" => (i18n::tr_zh_str("当前不可用"), pal.text_muted),
                                _ => (i18n::tr_zh_str("已停用"), pal.text_muted),
                            };
                            let switch_disabled = row.state == "unavailable";

                            v_flex()
                                .w_full()
                                .px(px(16.0))
                                .py(px(12.0))
                                .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                .gap(px(9.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(
                                            h_dir()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(12.0))
                                                .items_center()
                                                // 对标 WebView2 模块页微雕方盒图标底（消除大号裸染高饱和视觉压迫）
                                                .child(
                                                    div()
                                                        .size(px(36.0))
                                                        .rounded(px(9.0))
                                                        .flex_shrink_0()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .bg(if row.enabled {
                                                            pal.surface_elevated
                                                        } else {
                                                            pal.control_track
                                                        })
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .child(lucide_svg(row.icon, 18.0).text_color(
                                                            if row.enabled {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(3.0))
                                                        .child(
                                                            h_dir()
                                                                .min_w_0()
                                                                .gap(px(7.0))
                                                                .items_center()
                                                                .flex_wrap()
                                                                .child(truncated_text_with_tooltip(
                                                                    SharedString::from(format!(
                                                                        "plg-name-{}",
                                                                        row.norm_id
                                                                    )),
                                                                    row.name.clone(),
                                                                    13.2,
                                                                    FontWeight::SEMIBOLD,
                                                                    if row.enabled {
                                                                        pal.text_primary
                                                                    } else {
                                                                        pal.text_secondary
                                                                    },
                                                                ))
                                                                .child(status_pill(st_col, st_label, pal))
                                                                .when(row.is_external, |r| {
                                                                    r.child(status_pill(pal.accent, i18n::tr_zh_str("外部扩展"), pal))
                                                                }),
                                                        )
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                SharedString::from(format!(
                                                                    "plg-desc-{}",
                                                                    row.norm_id
                                                                )),
                                                                row.desc.clone(),
                                                                12.0,
                                                                FontWeight::MEDIUM,
                                                                pal.text_muted,
                                                            )
                                                            .w_full(),
                                                        )
                                                        .when(!row.related_pages.is_empty(), |col| {
                                                            col.child(
                                                                h_dir()
                                                                    .min_w_0()
                                                                    .pt(px(2.0))
                                                                    .gap(px(5.0))
                                                                    .flex_wrap()
                                                                    .items_center()
                                                                    .child(
                                                                        div()
                                                                            .flex_shrink_0()
                                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                                            .text_color(pal.text_muted)
                                                                            .child(i18n::tr_zh_str("关联页面：")),
                                                                    )
                                                                    .children(row.related_pages.iter().map(
                                                                        |(sub_pid, sub_lbl)| {
                                                                            let target_pid = (*sub_pid).to_string();
                                                                            let mod_name_rel = row.name.clone();
                                                                            h_dir()
                                                                                .id(SharedString::from(format!(
                                                                                    "plg-rel-{}-{}",
                                                                                    row.norm_id, sub_pid
                                                                                )))
                                                                                .flex_shrink_0()
                                                                                .px(px(7.0))
                                                                                .py(px(1.5))
                                                                                .rounded(px(R_CHIP))
                                                                                .bg(if row_enabled {
                                                                                    pal.surface_elevated
                                                                                } else {
                                                                                    pal.control_track
                                                                                })
                                                                                .border_1()
                                                                                .border_color(pal.border_hairline)
                                                                                .gap(px(3.0))
                                                                                .items_center()
                                                                                .when(row_enabled, |el| {
                                                                                    el.cursor_pointer().hover(move |s| {
                                                                                        s.border_color(pal.accent)
                                                                                            .text_color(pal.accent_text)
                                                                                    })
                                                                                })
                                                                                .when(!row_enabled, |el| {
                                                                                    el.opacity(0.55)
                                                                                        .tooltip(|w, cx| {
                                                                                            Tooltip::new(i18n::tr_zh_str("请先启用此模块后再访问关联页面"))
                                                                                                .build(w, cx)
                                                                                        })
                                                                                })
                                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                                .font_weight(FontWeight::MEDIUM)
                                                                                .text_color(if row_enabled {
                                                                                    pal.text_secondary
                                                                                } else {
                                                                                    pal.text_muted
                                                                                })
                                                                                .child(i18n::tr_zh(*sub_lbl))
                                                                                .child(
                                                                                    lucide_svg("arrow-up-right", 10.5)
                                                                                        .text_color(pal.text_muted),
                                                                                )
                                                                                .on_click(cx.listener(
                                                                                    move |this, _, _, cx| {
                                                                                        if !row_enabled {
                                                                                            this.toast_text = Some((
                                                                                                i18n::tr_zh_fmt_str("请先启用「{{mod_name_rel}}」模块后再访问关联页面", &[("mod_name_rel", &format!("{}", mod_name_rel))]),
                                                                                                true,
                                                                                            ));
                                                                                            cx.notify();
                                                                                            return;
                                                                                        }
                                                                                        this.navigate(
                                                                                            &target_pid,
                                                                                            None,
                                                                                            cx,
                                                                                        );
                                                                                    },
                                                                                ))
                                                                        },
                                                                    )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .flex_shrink_0()
                                                .gap(px(6.0))
                                                .items_center()
                                                .when_some(row.page_id, |r, pid| {
                                                    if row_enabled {
                                                        r.child(
                                                            std_button(
                                                                SharedString::from(format!("plg-go-{}", row.norm_id)),
                                                                i18n::tr_zh_str("进入配置"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .icon(t3k_btn_icon("sliders-horizontal"))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.navigate(pid, None, cx);
                                                            })),
                                                        )
                                                    } else {
                                                        r.child(
                                                            h_dir()
                                                                .id(SharedString::from(format!(
                                                                    "plg-go-dis-{}",
                                                                    row.norm_id
                                                                )))
                                                                .h(px(BTN_H_COMPACT))
                                                                .px(px(10.0))
                                                                .rounded(px(R_CONTROL))
                                                                .bg(pal.control_track)
                                                                .border_1()
                                                                .border_color(pal.border_hairline)
                                                                .gap(px(5.0))
                                                                .items_center()
                                                                .flex_shrink_0()
                                                                .opacity(0.55)
                                                                .tooltip(|w, cx| {
                                                                    Tooltip::new(i18n::tr_zh_str("请先启用此模块")).build(w, cx)
                                                                })
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.toast_text = Some((
                                                                        i18n::tr_zh_fmt_str("请先启用「{{name_for_cfg_tip}}」模块", &[("name_for_cfg_tip", &format!("{}", name_for_cfg_tip))]),
                                                                        true,
                                                                    ));
                                                                    cx.notify();
                                                                }))
                                                                .child(
                                                                    lucide_svg("sliders-horizontal", 13.0)
                                                                        .text_color(pal.text_muted),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(pal.text_muted)
                                                                        .child(i18n::tr_zh_str("进入配置")),
                                                                ),
                                                        )
                                                    }
                                                })
                                                .when(show_tech_meta && has_meta, |r| {
                                                    let mk = meta_key.clone();
                                                    r.child(
                                                        std_button(
                                                            SharedString::from(format!("plg-meta-btn-{}", row.norm_id)),
                                                            if meta_open { i18n::tr_zh_str("收起详情") } else { i18n::tr_zh_str("元数据") },
                                                            BTN_H_COMPACT,
                                                        )
                                                        .ghost()
                                                        .flex_shrink_0()
                                                        .icon(t3k_btn_icon("info"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let cur = this.ui_flags.get(&mk).copied().unwrap_or(false);
                                                            this.ui_flags.insert(mk.clone(), !cur);
                                                            cx.notify();
                                                        })),
                                                    )
                                                })
                                                .child(
                                                    Switch::new(SharedString::from(format!("plg-sw-{}", row.norm_id)))
                                                        .small()
                                                        .checked(row.enabled)
                                                        .disabled(switch_disabled)
                                                        .on_change(cx.listener(move |this, next_en, _, cx| {
                                                            if *next_en {
                                                                this.active_plugins.insert(norm_id.clone());
                                                            } else {
                                                                this.active_plugins.remove(&norm_id);
                                                            }
                                                            this.invoke_host_action_and_refresh(
                                                                "plugins.setEnabled",
                                                                json!({ "id": rpc_id, "enabled": *next_en }),
                                                                if *next_en {
                                                                    i18n::tr_zh_fmt_str("已启用「{{name_for_toast}}」模块", &[("name_for_toast", &format!("{}", name_for_toast))])
                                                                } else {
                                                                    i18n::tr_zh_fmt_str("已停用「{{name_for_toast}}」模块", &[("name_for_toast", &format!("{}", name_for_toast))])
                                                                },
                                                                "plugins",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        ),
                                )
                                // 加载失败诊断告警条
                                .when(!row.error_msg.is_empty(), |col| {
                                    col.child(
                                        h_dir()
                                            .px(px(10.0))
                                            .py(px(7.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(hex_alpha(0xEF4444, if pal.dark { 0x22 } else { 0x12 }))
                                            .border_1()
                                            .border_color(hex_alpha(0xEF4444, 0x70))
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(lucide_svg("circle-alert", 13.5).text_color(pal.danger))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.danger)
                                                    .child(i18n::tr_zh_fmt_str("模块异常诊断：{{time}}", &[("time", &format!("{}", row.error_msg))])),
                                            ),
                                    )
                                })
                                // QuickLook 真实 4 枚第三方文件管理器适配芯片（模块停用时同步灰显并附因果提示）
                                .when(row.norm_id == "quick_look", |col| {
                                    col.child(
                                        v_flex()
                                            .when(is_rtl(), |d| d.pr(px(42.0)))
                                            .when(!is_rtl(), |d| d.pl(px(42.0)))
                                            .gap(px(6.0))
                                            .when(!row_enabled, |box_c| {
                                                box_c.child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(lucide_svg("info", 12.5).text_color(pal.text_muted))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("QuickLook 模块已停用，以下第三方文件管理器适配器暂不生效；请先启用模块。")),
                                                        ),
                                                )
                                            })
                                            .child(
                                                h_dir()
                                                    .gap(px(6.0))
                                                    .flex_wrap()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("第三方文件管理器适配：")),
                                                    )
                                                    .children(ql_adapters.iter().map(|(k, lbl)| {
                                                        let on = self
                                                            .quicklook_adapters
                                                            .get(*k)
                                                            .and_then(Value::as_bool)
                                                            .unwrap_or(true);
                                                        let k_str = (*k).to_string();
                                                        let lbl_str = lbl.clone();
                                                        crate::ui_primitives::neutral_checkbox_tile(
                                                            SharedString::from(format!("ql-ad-{k}")),
                                                            SharedString::from(lbl.clone()),
                                                            row_enabled && on,
                                                            !row_enabled,
                                                            pal,
                                                        )
                                                        .when(!row_enabled, |el| {
                                                            el.tooltip(|w, cx| {
                                                                    Tooltip::new(
                                                                        i18n::tr_zh_str("QuickLook 模块已停用，请先启用模块后再调整适配器"),
                                                                    )
                                                                    .build(w, cx)
                                                                })
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if !row_enabled {
                                                                this.toast_text = Some((
                                                                    i18n::tr_zh_str("请先启用「空格快速预览 (QuickLook)」模块"),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let next_val = !on;
                                                            if let Some(obj) = this.quicklook_adapters.as_object_mut() {
                                                                obj.insert(k_str.clone(), json!(next_val));
                                                            } else {
                                                                this.quicklook_adapters =
                                                                    json!({ k_str.clone(): next_val });
                                                            }
                                                            this.invoke_host_action_and_refresh(
                                                                "quicklook.updateSettings",
                                                                json!({ "adapters": { k_str.clone(): next_val } }),
                                                                i18n::tr_zh_fmt_str("{{v1}} QuickLook 适配：{{lbl_str}}", &[("v1", &format!("{}", if next_val { i18n::tr_zh_str("已启用") } else { i18n::tr_zh_str("已关闭") })), ("lbl_str", &format!("{}", lbl_str))]),
                                                                "plugins",
                                                                cx,
                                                            );
                                                        }))
                                                    })),
                                            ),
                                    )
                                })
                                // 可折叠技术元数据与权限抽屉（Simple 模式默认隐藏）
                                .when(show_tech_meta && meta_open && has_meta, |col| {
                                    let mut kv_chips: Vec<String> = Vec::new();
                                    kv_chips.push(format!("ID: {}", row.rpc_id));
                                    if !row.file_name.is_empty() {
                                        kv_chips.push(i18n::tr_zh_fmt_str("文件: {{name}}", &[("name", &format!("{}", row.file_name))]));
                                    }
                                    if !row.version.is_empty() {
                                        kv_chips.push(i18n::tr_zh_fmt_str("版本: {{v1}}", &[("v1", &format!("{}", row.version))]));
                                    }
                                    if !row.abi_version.is_empty() {
                                        kv_chips.push(format!("ABI: {}", row.abi_version));
                                    }
                                    col.child(
                                        v_flex()
                                            .ml(px(42.0))
                                            .p(px(10.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(6.0))
                                            .child(
                                                h_dir()
                                                    .gap(px(6.0))
                                                    .flex_wrap()
                                                    .children(kv_chips.into_iter().map(|kv| {
                                                        div()
                                                            .px(px(7.0))
                                                            .py(px(2.0))
                                                            .rounded(px(R_CHIP))
                                                            .bg(pal.surface_bg)
                                                            .border_1()
                                                            .border_color(pal.border_hairline)
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_family(cached_mono_font_family())
                                                            .text_color(pal.text_secondary)
                                                            .child(kv)
                                                    })),
                                            )
                                            .when(!row.capabilities.is_empty(), |box_c| {
                                                box_c.child(
                                                    h_dir()
                                                        .gap(px(5.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("提供能力：")),
                                                        )
                                                        .children(row.capabilities.iter().map(|cap| {
                                                            status_pill(pal.accent, cap.clone(), pal)
                                                        })),
                                                )
                                            })
                                            .when(!row.permissions.is_empty(), |box_c| {
                                                box_c.child(
                                                    h_dir()
                                                        .gap(px(5.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("声明权限：")),
                                                        )
                                                        .children(row.permissions.iter().map(|perm| {
                                                            status_pill(pal.warning, perm.clone(), pal)
                                                        })),
                                                )
                                            }),
                                    )
                                })
                        })),
                );
        }

        if !matched_any {
            root = root.child(
                elevated_card(pal)
                    .p(px(28.0))
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(crate::typography::TYPE_BODY))
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("未找到符合筛选条件的功能模块或扩展")),
                    ),
            );
        }

        root
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 快捷键中心工作台 (hotkeys) — 全中文译名 + 7 域 + 7 维筛选 + 单热键排除 + 7 项上下文快捷键
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_hotkeys_page(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let search_inp = self.get_or_create_input(
            "hk-search",
            &i18n::tr_zh_str("搜索中文功能名、快捷键组合（如 Alt+Q）或英文键名..."),
            window,
            cx,
        );
        let query = search_inp.read(cx).value().trim().to_ascii_lowercase();
        let health_filter = self
            .ui_strings
            .get("hk_health_filter")
            .cloned()
            .unwrap_or_else(|| "all".to_string());

        // 结构化热键列表（离线时降级读取 domains["hotkeys"]）
        #[derive(Clone)]
        struct HotkeyRowData {
            raw_name: String,
            display_name: String,
            shortcut: String,
            conflict: bool,
            conflict_internal: bool,
            conflict_with: String,
            session_only: bool,
        }

        let raw_items: Vec<Value> = if !self.hotkeys_list.is_empty() {
            self.hotkeys_list.clone()
        } else if let Some(obj) = self.domains.get("hotkeys").and_then(Value::as_object) {
            obj.iter()
                .map(|(k, v)| json!({ "name": k, "shortcut": v.as_str().unwrap_or("") }))
                .collect()
        } else {
            Vec::new()
        };

        let all_hk_rows: Vec<HotkeyRowData> = raw_items
            .iter()
            .filter_map(|item| {
                let raw_name = item.get("name").and_then(Value::as_str)?.trim().to_string();
                if raw_name.is_empty() {
                    return None;
                }
                let shortcut = item
                    .get("shortcut")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let registered = item.get("registered").and_then(Value::as_bool);
                let armed = item.get("armed").and_then(Value::as_bool).unwrap_or(true);
                let raw_conflict = item.get("conflict").and_then(Value::as_bool).unwrap_or(false)
                    || self.hotkey_conflicts.contains_key(&raw_name);
                let conflict_type = item
                    .get("conflictType")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let conflict_internal = conflict_type.eq_ignore_ascii_case("internal");
                let unregistered_external = registered == Some(false) && !shortcut.is_empty() && armed;
                let conflict_external = conflict_type.eq_ignore_ascii_case("external")
                    || (!conflict_internal && (unregistered_external || raw_conflict));
                let conflict = conflict_internal || conflict_external;
                let mut conflict_with = item
                    .get("conflictWith")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .or_else(|| self.hotkey_conflicts.get(&raw_name).cloned())
                    .unwrap_or_default();
                if conflict_external && conflict_with.trim().is_empty() {
                    conflict_with = i18n::tr_zh_str("已被其他系统或第三方程序占用");
                }
                let session_only_flag = item.get("sessionOnly").and_then(Value::as_bool).unwrap_or(false);
                let session_only = !shortcut.is_empty() && !conflict && (!armed || session_only_flag);
                let display_name = i18n::t_or_str(
                    "",
                    &resolve_hotkey_display_name(&raw_name, true),
                    &resolve_hotkey_display_name(&raw_name, false),
                );
                Some(HotkeyRowData {
                    raw_name,
                    display_name,
                    shortcut,
                    conflict,
                    conflict_internal,
                    conflict_with,
                    session_only,
                })
            })
            .collect();

        // 7 维健康统计计数
        let cnt_all_global = all_hk_rows.len();
        let cnt_active = all_hk_rows
            .iter()
            .filter(|r| !r.shortcut.is_empty() && !r.conflict && !r.session_only)
            .count();
        let cnt_session = all_hk_rows.iter().filter(|r| r.session_only).count();
        let cnt_conf_int = all_hk_rows.iter().filter(|r| r.conflict && r.conflict_internal).count();
        let cnt_conf_ext = all_hk_rows.iter().filter(|r| r.conflict && !r.conflict_internal).count();
        let cnt_unbound = all_hk_rows.iter().filter(|r| r.shortcut.is_empty()).count();
        let cnt_contextual = 7usize;

        let health_pills: Vec<(&'static str, String, Hsla)> = vec![
            ("all", i18n::tr_zh_fmt_str("全部 ({{count}})", &[("count", &format!("{}", cnt_all_global + cnt_contextual))]), pal.accent),
            ("active", i18n::tr_zh_fmt_str("生效中 ({{cnt_active}})", &[("cnt_active", &format!("{}", cnt_active))]), pal.success),
            ("session_only", i18n::tr_zh_fmt_str("仅会话生效 ({{cnt_session}})", &[("cnt_session", &format!("{}", cnt_session))]), pal.warning),
            ("conflict_internal", i18n::tr_zh_fmt_str("内部冲突 ({{cnt_conf_int}})", &[("cnt_conf_int", &format!("{}", cnt_conf_int))]), pal.danger),
            ("conflict_external", i18n::tr_zh_fmt_str("外部冲突 ({{cnt_conf_ext}})", &[("cnt_conf_ext", &format!("{}", cnt_conf_ext))]), pal.danger),
            ("unbound", i18n::tr_zh_fmt_str("未绑定 ({{cnt_unbound}})", &[("cnt_unbound", &format!("{}", cnt_unbound))]), pal.text_muted),
            ("contextual", i18n::tr_zh_fmt_str("功能内快捷键 ({{cnt_contextual}})", &[("cnt_contextual", &format!("{}", cnt_contextual))]), pal.accent),
        ];

        // 过滤全局热键并按 SSOT 7 域分组
        let filtered_hk: Vec<HotkeyRowData> = all_hk_rows
            .into_iter()
            .filter(|r| match health_filter.as_str() {
                "active" => !r.shortcut.is_empty() && !r.conflict && !r.session_only,
                "session_only" => r.session_only,
                "conflict_internal" => r.conflict && r.conflict_internal,
                "conflict_external" => r.conflict && !r.conflict_internal,
                "unbound" => r.shortcut.is_empty(),
                "contextual" => false,
                _ => true,
            })
            .filter(|r| {
                if query.is_empty() {
                    return true;
                }
                r.display_name.to_ascii_lowercase().contains(&query)
                    || r.raw_name.to_ascii_lowercase().contains(&query)
                    || r.shortcut.to_ascii_lowercase().contains(&query)
            })
            .collect();

        let grouped = group_hotkey_names(&filtered_hk, |r| &r.raw_name);
        let show_contextual = health_filter == "all" || health_filter == "contextual";

        let mut root = v_flex()
            .gap(px(14.0))
            // 1. 顶部搜索与全局操作条
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .max_w(px(380.0))
                            .child(Input::new(&search_inp).cleanable(true)),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button("hk-reload-btn", i18n::tr_zh_str("重新检测冲突"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_domain_for_page("hotkeys", cx);
                                        this.toast_text = Some((i18n::tr_zh_str("已重新扫描全部全局热键注册状态"), false));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("hk-open-gexcl-pick", i18n::tr_zh_str("从屏幕抓取 / 排除应用"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("crosshair"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_window_picker_modal(
                                            "global_excl",
                                            i18n::tr_zh_str("选择全局热键免打扰进程"),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 2. 7 维可点击健康统计筛选胶囊条
            .child(
                h_dir()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(health_pills.into_iter().map(|(fid, lbl, dot_col)| {
                        let active = health_filter == fid;
                        let next_f = fid.to_string();
                        h_dir()
                            .id(SharedString::from(format!("hk-health-{fid}")))
                            .h(px(BTN_H_COMPACT))
                            .px(px(10.0))
                            .rounded(px(R_CHIP))
                            .gap(px(6.0))
                            .items_center()
                            .cursor_pointer()
                            .bg(if active { pal.surface_bg } else { pal.surface_elevated })
                            .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                            .when(!active, |el| {
                                el.border_1()
                                    .border_color(pal.border_hairline)
                                    .hover(move |s| s.bg(pal.wash))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui_strings.insert("hk_health_filter".into(), next_f.clone());
                                cx.notify();
                            }))
                            .child(div().size(px(6.5)).rounded(px(99.0)).bg(dot_col))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active { pal.accent_text } else { pal.text_secondary })
                                    .child(lbl),
                            )
                    })),
            );

        // 3. 7 域快速跳转分段条（同步联动全局快捷键与下方功能内上下文快捷键）
        root = root.child(
            h_dir()
                .gap(px(5.0))
                .flex_wrap()
                .child(
                    selectable_chip(
                        "hk-dom-all",
                        i18n::tr_zh_str("全部 7 域"),
                        self.hotkey_filter_domain == "all",
                        pal,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.hotkey_filter_domain = "all";
                        cx.notify();
                    })),
                )
                .children(HOTKEY_DOMAIN_SPECS.iter().map(|spec| {
                    let dk = hotkey_domain_key(spec.id);
                    let active = self.hotkey_filter_domain == dk;
                    selectable_chip(
                        SharedString::from(format!("hk-dom-{dk}")),
                        i18n::t_or_str("", spec.title_zh, spec.title_en),
                        active,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.hotkey_filter_domain = dk;
                        cx.notify();
                    }))
                })),
        );

        // 4. 7 域有序分组全局热键卡片（自然流式随外层主页面滚动，无固定高度二次滚动框）
        if health_filter != "contextual" {
            let mut rendered_groups = 0usize;
            for (dom_spec, rows) in grouped {
                let dk = hotkey_domain_key(dom_spec.id);
                if self.hotkey_filter_domain != "all" && self.hotkey_filter_domain != dk {
                    continue;
                }
                rendered_groups += 1;
                let dom_icon = hotkey_domain_icon(dom_spec.icon);

                root = root
                    .child(
                        h_dir()
                            .pt(px(4.0))
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg(dom_icon, 13.5).text_color(pal.text_muted))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(format!("{} ({})", i18n::t_or_str("", dom_spec.title_zh, dom_spec.title_en), rows.len())),
                            ),
                    )
                    .child(
                        elevated_card(pal)
                            .overflow_hidden()
                            .children(rows.into_iter().enumerate().map(|(i, row)| {
                                let raw_name = row.raw_name.clone();
                                let rec_name = raw_name.clone();
                                let clr_name = raw_name.clone();
                                let excl_name = raw_name.clone();
                                let is_recording = self.recording_hotkey.as_deref() == Some(raw_name.as_str());
                                let excl_apps: Vec<String> = self
                                    .per_hotkey_exclusions
                                    .get(&raw_name)
                                    .cloned()
                                    .unwrap_or_default();
                                let supports_excl = hotkey_supports_app_exclusion(&raw_name);
                                let row_group = SharedString::from(format!("hk-row-{raw_name}"));

                                h_dir()
                                    .group(row_group.clone())
                                    .w_full()
                                    .min_w_0()
                                    .min_h(px(52.0))
                                    .px(px(16.0))
                                    .py(px(8.0))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(200.0))
                                            .gap(px(3.0))
                                            .child(
                                                h_dir()
                                                    .min_w_0()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(truncated_text_with_tooltip(
                                                        SharedString::from(format!("hk-name-{raw_name}")),
                                                        row.display_name.clone(),
                                                        13.0,
                                                        FontWeight::MEDIUM,
                                                        pal.text_primary,
                                                    ))
                                                    .when(row.session_only, |r| {
                                                        r.child(status_pill(pal.warning, i18n::tr_zh_str("仅会话生效"), pal))
                                                    })
                                                    .when(row.conflict, |r| {
                                                        r.child(status_pill(
                                                            pal.danger,
                                                            if row.conflict_internal {
                                                                i18n::tr_zh_str("内部冲突")
                                                            } else {
                                                                i18n::tr_zh_str("外部占用")
                                                            },
                                                            pal,
                                                        ))
                                                    }),
                                            )
                                            .when(row.conflict && !row.conflict_with.is_empty(), |c| {
                                                c.child(
                                                    truncated_text_with_tooltip(
                                                        SharedString::from(format!("hk-conf-{raw_name}")),
                                                        i18n::tr_zh_fmt_str("冲突对象：{{v1}}", &[("v1", &format!("{}", row.conflict_with))]),
                                                        11.8,
                                                        FontWeight::MEDIUM,
                                                        pal.danger,
                                                    )
                                                    .w_full(),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .child(
                                                        hotkey_recorder_slot(
                                                            SharedString::from(format!("hk-rec-{raw_name}")),
                                                            is_recording,
                                                            row.conflict,
                                                            pal,
                                                        )
                                                        .tooltip(|w, cx| {
                                                            Tooltip::new(i18n::tr_zh_str("点击录制或修改全局快捷键")).build(w, cx)
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if is_recording {
                                                                this.cancel_hotkey_recording(cx);
                                                            } else {
                                                                this.begin_hotkey_recording(rec_name.clone(), cx);
                                                            }
                                                        }))
                                                        .child(if is_recording {
                                                            sys_hotkey_recording_prompt(i18n::tr_zh_str("请按下组合键..."), pal)
                                                                .into_any_element()
                                                        } else if row.shortcut.is_empty() {
                                                            sys_hotkey_empty_prompt(i18n::tr_zh_str("未绑定 · 点击录制"), pal)
                                                                .into_any_element()
                                                        } else {
                                                            kbd_combo(&row.shortcut, pal).into_any_element()
                                                        }),
                                                    ),
                                            )
                                            // 右对齐固定宽度「避让应用」操作轨（方案 B：空态仅整行悬停浮现，已配置常驻柔和微胶囊）
                                            .child(
                                                h_dir()
                                                    .w(px(HOTKEY_EXCLUSION_RAIL_WIDTH_PX))
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(supports_excl, |slot| {
                                                        slot.child(
                                                            hotkey_exclusion_trigger(
                                                                SharedString::from(format!("hk-excl-{raw_name}")),
                                                                row_group.clone(),
                                                                &excl_apps,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.open_hotkey_exclusion_modal(excl_name.clone(), cx);
                                                            })),
                                                        )
                                                    }),
                                            )
                                            .child(if !row.shortcut.is_empty() {
                                                sys_flat_trash_button(
                                                    SharedString::from(format!("hk-clr-{raw_name}")),
                                                    i18n::tr_zh_str("清空此快捷键"),
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.apply_hotkey_binding(&clr_name, "", cx);
                                                }))
                                                .into_any_element()
                                            } else {
                                                div().w(px(26.0)).flex_shrink_0().into_any_element()
                                            }),
                                    )
                            })),
                    );
            }

            if rendered_groups == 0 {
                root = root.child(
                    elevated_card(pal)
                        .p(px(24.0))
                        .items_center()
                        .child(
                            div()
                                .text_size(px(crate::typography::TYPE_BODY))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_str("当前筛选条件下暂无匹配的全局快捷键")),
                        ),
                );
            }
        }

        // 5. 独立功能内上下文快捷键卡片（与上方 7 域筛选联动过滤）
        if show_contextual {
            if let Some(ctx_el) = self.render_contextual_hotkeys_card(
                pal,
                &query,
                self.hotkey_filter_domain,
                health_filter == "contextual",
                cx,
            ) {
                root = root.child(ctx_el);
            }
        }

        // 6. 单层精致折叠式全局免打扰排除应用名单（消除双层套娃卡片）
        root.child(
            elevated_card(pal)
                .p(px(14.0))
                .gap(px(10.0))
                .child(
                    h_dir()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(8.0))
                                .items_center()
                                .child(lucide_svg("shield", 14.5).text_color(pal.text_secondary))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr_zh_str("全局免打扰排除应用名单")),
                                )
                                .child(status_pill(
                                    pal.text_muted,
                                    i18n::tr_zh_fmt_str("{{count}} 个进程", &[("count", &format!("{}", self.global_exclusions.len()))]),
                                    pal,
                                )),
                        )
                        .child(
                            std_button(
                                "hk-toggle-gexcl",
                                if self.hotkey_exclusions_open { i18n::tr_zh_str("收起名单") } else { i18n::tr_zh_str("展开编辑") },
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon(if self.hotkey_exclusions_open {
                                "chevron-down"
                            } else {
                                icon_chevron_forward()
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.hotkey_exclusions_open = !this.hotkey_exclusions_open;
                                cx.notify();
                            })),
                        ),
                )
                .when(self.hotkey_exclusions_open, |col| {
                    col.child(flat_divider(pal))
                        .child(self.render_global_exclusions_body(pal, true, cx))
                }),
        )
    }

    /// 独立渲染 7 项功能内上下文快捷键（与 7 域筛选严格联动过滤）
    fn render_contextual_hotkeys_card(
        &self,
        pal: GpuiPalette,
        query: &str,
        domain_filter: &str,
        show_empty_placeholder: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        struct InlineCtxKey {
            setting_id: &'static str,
            title: String,
            desc: String,
            badge: String,
            domains: &'static [&'static str],
        }

        let inline_specs = [
            InlineCtxKey {
                setting_id: "cap-sc-pin",
                title: i18n::tr_zh_str("截图选区内 · 贴图置顶"),
                desc: i18n::tr_zh_str("在拉起截图框选状态中直接将选区生成桌面置顶贴图"),
                badge: i18n::tr_zh_str("截图选区"),
                domains: &["core", "pin_ocr"],
            },
            InlineCtxKey {
                setting_id: "cap-sc-ocr",
                title: i18n::tr_zh_str("截图选区内 · 离线 OCR 识字"),
                desc: i18n::tr_zh_str("在截图选区中一键拉起离线文本识别并复制结果"),
                badge: i18n::tr_zh_str("截图选区"),
                domains: &["core", "pin_ocr"],
            },
            InlineCtxKey {
                setting_id: "cap-sc-translate",
                title: i18n::tr_zh_str("截图选区内 · 划区翻译"),
                desc: i18n::tr_zh_str("在截图选区中对选中文字实时进行双语对照翻译"),
                badge: i18n::tr_zh_str("截图选区"),
                domains: &["core", "pin_ocr"],
            },
            InlineCtxKey {
                setting_id: "cap-sc-qrcode",
                title: i18n::tr_zh_str("截图选区内 · 二维码识别"),
                desc: i18n::tr_zh_str("直接解码截图选区内的二维码 / 条码内容"),
                badge: i18n::tr_zh_str("截图选区"),
                domains: &["core", "pin_ocr"],
            },
            InlineCtxKey {
                setting_id: "cap-sc-scroll",
                title: i18n::tr_zh_str("截图选区内 · 滚动长截图"),
                desc: i18n::tr_zh_str("在截图选区中直接切入自动滚动长图拼接模式"),
                badge: i18n::tr_zh_str("截图选区"),
                domains: &["core"],
            },
        ];

        let domain_matches = |doms: &[&str]| -> bool {
            domain_filter == "all" || doms.contains(&domain_filter)
        };

        // 单一事实源 (SSOT)：严格从 settings_model::schema `cap-reg-key` 读取与 C++ CaptureRegionHistory
        // 100% 对齐的 5 项合法选项（R / ` / F2 / F4 / ""禁用），彻底杜绝手写伪选项导致点击无效或禁用不高亮
        let reg_history_def = find_setting_by_id("cap-reg-key");
        let reg_history_choices = reg_history_def.map(|d| d.choices).unwrap_or(&[]);

        let cur_setting_str = |setting_id: &str| -> (String, String) {
            if let Some(def) = find_setting_by_id(setting_id) {
                let dft = default_value(def)
                    .as_str()
                    .map(String::from)
                    .unwrap_or_default();
                let resolved = resolve_domain_value(&self.domains, def);
                let cur = resolved
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| dft.clone());
                (cur, dft)
            } else {
                (String::new(), String::new())
            }
        };

        let (reg_cur, _) = cur_setting_str("cap-reg-key");
        let (srch_prev_cur, srch_prev_dft) = cur_setting_str("srch-preview-sc");
        let srch_target = "setting:srch-preview-sc".to_string();
        let srch_recording = self.inline_hotkey_target.as_deref() == Some(srch_target.as_str());

        let matches_query = |t: &str, d: &str, sc: &str| -> bool {
            query.is_empty()
                || t.to_ascii_lowercase().contains(query)
                || d.to_ascii_lowercase().contains(query)
                || sc.to_ascii_lowercase().contains(query)
        };

        let mut rows: Vec<gpui_kit::AnyElement> = Vec::new();
        for spec in inline_specs {
            if !domain_matches(spec.domains) {
                continue;
            }
            let (cur, dft) = cur_setting_str(spec.setting_id);
            if !matches_query(&spec.title, &spec.desc, &cur) {
                continue;
            }
            let target_key = format!("setting:{}", spec.setting_id);
            let is_rec = self.inline_hotkey_target.as_deref() == Some(target_key.as_str());
            let sid = spec.setting_id;
            let dft_reset = dft.clone();
            let modified = !dft.is_empty() && cur != dft;
            let idx = rows.len();

            rows.push(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .min_h(px(48.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(210.0))
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(truncated_text_with_tooltip(
                                        SharedString::from(format!("ctx-title-{sid}")),
                                        spec.title.clone(),
                                        13.0,
                                        FontWeight::MEDIUM,
                                        pal.text_primary,
                                    ))
                                    .child(status_pill(pal.accent, spec.badge.clone(), pal)),
                            )
                            .child(
                                truncated_text_with_tooltip(
                                    SharedString::from(format!("ctx-desc-{sid}")),
                                    spec.desc.clone(),
                                    12.0,
                                    FontWeight::MEDIUM,
                                    pal.text_muted,
                                )
                                .w_full(),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        hotkey_recorder_slot(
                                            SharedString::from(format!("ctx-hk-{sid}")),
                                            is_rec,
                                            false,
                                            pal,
                                        )
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::tr_zh_str("点击录制单键或组合键")).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if is_rec {
                                                this.cancel_hotkey_recording(cx);
                                            } else {
                                                this.begin_inline_hotkey_recording(target_key.clone(), true, cx);
                                            }
                                        }))
                                        .child(if is_rec {
                                            sys_hotkey_recording_prompt(i18n::tr_zh_str("请按单键或组合键..."), pal)
                                                .into_any_element()
                                        } else if cur.is_empty() {
                                            sys_hotkey_empty_prompt(i18n::tr_zh_str("未设置 · 点击录制"), pal).into_any_element()
                                        } else {
                                            kbd_combo(&cur, pal).into_any_element()
                                        }),
                                    ),
                            )
                            .when(modified, |r| {
                                r.child(
                                    std_button(
                                        SharedString::from(format!("ctx-rst-{sid}")),
                                        i18n::tr_zh_str("恢复默认"),
                                        BTN_H_COMPACT,
                                    )
                                    .ghost()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(def) = find_setting_by_id(sid) {
                                            this.commit_setting(def, json!(dft_reset), cx);
                                        }
                                    })),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }

        // 第 6 项：历史选区轮换键 (cap-reg-key · 归属 core)
        if domain_matches(&["core"])
            && matches_query(&i18n::tr_zh_str("截图选区内 · 历史选区轮换键"), &i18n::tr_zh_str("快速循环调用最近保存的截图选区几何范围"), &reg_cur)
        {
            let idx = rows.len();
            rows.push(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .min_h(px(48.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(210.0))
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(truncated_text_with_tooltip(
                                        "ctx-title-cap-reg",
                                        i18n::tr_zh_str("截图选区内 · 历史选区轮换键"),
                                        13.0,
                                        FontWeight::MEDIUM,
                                        pal.text_primary,
                                    ))
                                    .child(status_pill(pal.accent, i18n::tr_zh_str("截图选区"), pal)),
                            )
                            .child(
                                truncated_text_with_tooltip(
                                    "ctx-desc-cap-reg",
                                    i18n::tr_zh_str("在拉起截图遮罩时按此键快速循环切换历史保存的选区范围"),
                                    12.0,
                                    FontWeight::MEDIUM,
                                    pal.text_muted,
                                )
                                .w_full(),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(5.0))
                            .flex_wrap()
                            .children(reg_history_choices.iter().enumerate().map(|(ci, opt)| {
                                let val = opt.value;
                                let lbl = i18n::t_or(opt.label_key, opt.fallback_zh, opt.fallback_en);
                                let active = if val.is_empty() {
                                    reg_cur.is_empty() || reg_cur.eq_ignore_ascii_case("disabled")
                                } else {
                                    reg_cur.eq_ignore_ascii_case(val)
                                };
                                let next_v = val.to_string();
                                selectable_chip(
                                    SharedString::from(format!("ctx-reg-{ci}")),
                                    lbl,
                                    active,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(def) = find_setting_by_id("cap-reg-key") {
                                        this.commit_setting(def, json!(next_v), cx);
                                    }
                                }))
                            })),
                    )
                    .into_any_element(),
            );
        }

        // 第 7 项：搜索窗口内快速预览键 (srch-preview-sc · 归属 core)
        if domain_matches(&["core"])
            && matches_query(
                &i18n::tr_zh_str("搜索窗口内 · 快速预览键 (QuickLook)"),
                &i18n::tr_zh_str("在全局搜索结果列表选中条目时快速唤起悬浮预览"),
                &srch_prev_cur,
            )
        {
            let idx = rows.len();
            let modified = !srch_prev_dft.is_empty() && srch_prev_cur != srch_prev_dft;
            rows.push(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .min_h(px(48.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(210.0))
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(truncated_text_with_tooltip(
                                        "ctx-title-srch-preview",
                                        i18n::tr_zh_str("搜索窗口内 · 快速预览键 (QuickLook)"),
                                        13.0,
                                        FontWeight::MEDIUM,
                                        pal.text_primary,
                                    ))
                                    .child(status_pill(pal.success, i18n::tr_zh_str("全局搜索"), pal)),
                            )
                            .child(
                                truncated_text_with_tooltip(
                                    "ctx-desc-srch-preview",
                                    i18n::tr_zh_str("在搜索窗口选中文件时即时预览；保留键提醒：请勿绑定 Enter / Esc / 方向键"),
                                    12.0,
                                    FontWeight::MEDIUM,
                                    pal.text_muted,
                                )
                                .w_full(),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        hotkey_recorder_slot(
                                            "ctx-hk-srch-preview",
                                            srch_recording,
                                            false,
                                            pal,
                                        )
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::tr_zh_str("点击录制快速预览快捷键")).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if srch_recording {
                                                this.cancel_hotkey_recording(cx);
                                            } else {
                                                this.begin_inline_hotkey_recording(srch_target.clone(), true, cx);
                                            }
                                        }))
                                        .child(if srch_recording {
                                            sys_hotkey_recording_prompt(i18n::tr_zh_str("请按下快捷键..."), pal)
                                                .into_any_element()
                                        } else if srch_prev_cur.is_empty() {
                                            sys_hotkey_empty_prompt(i18n::tr_zh_str("未设置 · 点击录制"), pal).into_any_element()
                                        } else {
                                            kbd_combo(&srch_prev_cur, pal).into_any_element()
                                        }),
                                    ),
                            )
                            .when(modified, |r| {
                                r.child(
                                    std_button("ctx-rst-srch-preview", i18n::tr_zh_str("恢复默认"), BTN_H_COMPACT)
                                        .ghost()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("rotate-ccw"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(def) = find_setting_by_id("srch-preview-sc") {
                                                this.commit_setting(def, json!(srch_prev_dft), cx);
                                            }
                                        })),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }

        if rows.is_empty() && !show_empty_placeholder {
            return None;
        }

        let heading_text = if domain_filter == "all" {
            i18n::tr_zh_fmt_str("功能内上下文快捷键 ({{count}} / 7)", &[("count", &format!("{}", rows.len()))])
        } else {
            i18n::tr_zh_fmt_str("功能内上下文快捷键（当前域匹配 {{count}} 项）", &[("count", &format!("{}", rows.len()))])
        };

        Some(
            v_flex()
                .gap(px(8.0))
                .child(
                    h_dir()
                        .pt(px(4.0))
                        .gap(px(6.0))
                        .items_center()
                        .child(lucide_svg("keyboard", 13.5).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_muted)
                                .child(heading_text),
                        ),
                )
                .child(if rows.is_empty() {
                    elevated_card(pal)
                        .p(px(18.0))
                        .items_center()
                        .child(
                            div()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_str("当前筛选域或关键词下暂无匹配的功能内上下文快捷键")),
                        )
                        .into_any_element()
                } else {
                    elevated_card(pal)
                        .overflow_hidden()
                        .children(rows)
                        .into_any_element()
                })
                .into_any_element(),
        )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 动作流与超级面板工作台 (workflows)
    // ═══════════════════════════════════════════════════════════════════════════
    fn trigger_workflow_dry_run(
        &mut self,
        wf_id: &str,
        steps: &[String],
        output_action: &str,
        raw_sample: &str,
        cx: &mut Context<Self>,
    ) {
        let expanded = wf_expand_sample_escapes(raw_sample);
        if expanded.trim().is_empty() {
            self.ui_flags.insert("wf_dry_run_loading".into(), false);
            self.ui_values.insert(
                "wf_dry_run_result".into(),
                json!({
                    "success": false,
                    "id": wf_id,
                    "input": "",
                    "output": "",
                    "outputAction": output_action,
                    "providerUsed": "",
                    "error": "empty_input"
                }),
            );
            cx.notify();
            return;
        }
        if is_ipc_connected() {
            self.ui_flags.insert("wf_dry_run_loading".into(), true);
            self.fetch_rpc_into(
                "_wf_dry_run",
                "workflow.dryRun",
                json!({
                    "id": wf_id,
                    "sampleText": expanded
                }),
                cx,
            );
        } else {
            self.ui_flags.insert("wf_dry_run_loading".into(), false);
            match wf_offline_dry_run_preview(steps, &expanded) {
                Ok(out) => {
                    self.ui_values.insert(
                        "wf_dry_run_result".into(),
                        json!({
                            "success": true,
                            "id": wf_id,
                            "input": expanded,
                            "output": out,
                            "outputAction": output_action,
                            "providerUsed": "",
                            "error": ""
                        }),
                    );
                }
                Err(err) => {
                    self.ui_values.insert(
                        "wf_dry_run_result".into(),
                        json!({
                            "success": false,
                            "id": wf_id,
                            "input": expanded,
                            "output": "",
                            "outputAction": output_action,
                            "providerUsed": "",
                            "error": err
                        }),
                    );
                }
            }
        }
        cx.notify();
    }

    pub(super) fn render_workflows_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items: Vec<Value> = if !self.workflows_catalog.is_empty() {
            self.workflows_catalog.clone()
        } else {
            fallback_builtin_workflows()
        };

        // 从真实热键状态读取指定全局热键及其冲突状态（杜绝任何硬编码假快捷键）
        let read_real_hotkey = |hk_name: &str| -> (String, bool) {
            let from_domain = self
                .domains
                .get("hotkeys")
                .and_then(|v| v.get(hk_name))
                .and_then(Value::as_str)
                .map(str::trim)
                .map(String::from);
            let list_item = self
                .hotkeys_list
                .iter()
                .find(|it| it.get("name").and_then(Value::as_str) == Some(hk_name));
            let shortcut = from_domain
                .or_else(|| {
                    list_item
                        .and_then(|it| it.get("shortcut").and_then(Value::as_str))
                        .map(str::trim)
                        .map(String::from)
                })
                .unwrap_or_default();
            let conflict = self.hotkey_conflicts.contains_key(hk_name)
                || list_item
                    .map(|it| {
                        let c = it.get("conflict").and_then(Value::as_bool).unwrap_or(false);
                        let reg = it.get("registered").and_then(Value::as_bool);
                        let armed = it.get("armed").and_then(Value::as_bool).unwrap_or(true);
                        let ctype = it.get("conflictType").and_then(Value::as_str).unwrap_or("");
                        c || ctype.eq_ignore_ascii_case("internal")
                            || ctype.eq_ignore_ascii_case("external")
                            || (reg == Some(false) && !shortcut.is_empty() && armed)
                    })
                    .unwrap_or(false);
            (shortcut, conflict)
        };

        let (super_panel_hk, super_panel_conflict) = read_real_hotkey("Super Panel");
        let super_panel_rec = self.recording_hotkey.as_deref() == Some("Super Panel");
        let (translate_inplace_hk, translate_inplace_conflict) = read_real_hotkey("Translate In-Place");
        let translate_inplace_rec = self.recording_hotkey.as_deref() == Some("Translate In-Place");

        let input_opts: [(&'static str, String); 5] = [
            ("selected_text", workflow_token_zh("selected_text")),
            ("selected_files", workflow_token_zh("selected_files")),
            ("clipboard", workflow_token_zh("clipboard")),
            ("region_capture", workflow_token_zh("region_capture")),
            ("smart_auto", workflow_token_zh("smart_auto")),
        ];
        let step_opts: [(&'static str, String); 12] = [
            ("clean_newlines", workflow_token_zh("clean_newlines")),
            ("trim_text", workflow_token_zh("trim_text")),
            ("normalize_spaces", workflow_token_zh("normalize_spaces")),
            ("translate", workflow_token_zh("translate")),
            ("ocr", workflow_token_zh("ocr")),
            ("extract_urls", workflow_token_zh("extract_urls")),
            ("to_uppercase", workflow_token_zh("to_uppercase")),
            ("to_lowercase", workflow_token_zh("to_lowercase")),
            ("url_encode", workflow_token_zh("url_encode")),
            ("url_decode", workflow_token_zh("url_decode")),
            ("base64_encode", workflow_token_zh("base64_encode")),
            ("base64_decode", workflow_token_zh("base64_decode")),
        ];
        let out_opts: [(&'static str, String); 7] = [
            ("copy_clipboard", workflow_token_zh("copy_clipboard")),
            ("replace_inplace", workflow_token_zh("replace_inplace")),
            ("popup_translate", workflow_token_zh("popup_translate")),
            ("send_to_todo", workflow_token_zh("send_to_todo")),
            ("web_search", workflow_token_zh("web_search")),
            ("pin_clipboard", workflow_token_zh("pin_clipboard")),
            ("toast", workflow_token_zh("toast")),
        ];

        // 动作流新建 / 编辑 / 复制改写草稿态
        let editing_id = self
            .ui_strings
            .get("wf_editing_id")
            .cloned()
            .unwrap_or_default();
        let is_editing = !editing_id.is_empty();
        let is_duplicating = self
            .ui_flags
            .get("wf_duplicating_preset")
            .copied()
            .unwrap_or(false);
        let draft_input = self
            .ui_strings
            .get("wf_draft_input")
            .cloned()
            .unwrap_or_else(|| self.wf_new_input.to_string());
        let draft_output = self
            .ui_strings
            .get("wf_draft_output")
            .cloned()
            .unwrap_or_else(|| self.wf_new_output.to_string());
        let draft_steps: Vec<String> = self
            .ui_values
            .get("wf_draft_steps")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec![self.wf_new_step.to_string()]);

        let mut draft_preview_chips: Vec<(String, u32)> = vec![(workflow_token_zh(&draft_input), pal.accent_hex)];
        for st in &draft_steps {
            draft_preview_chips.push((workflow_token_zh(st), pal.accent_hex));
        }
        draft_preview_chips.push((workflow_token_zh(&draft_output), pal.accent_hex));

        // 实时试炼沙盒状态
        let sandbox_wf_id = self
            .ui_strings
            .get("wf_sandbox_id")
            .cloned()
            .unwrap_or_default();
        let sandbox_wf = if !sandbox_wf_id.is_empty() {
            items
                .iter()
                .find(|w| w.get("id").and_then(Value::as_str) == Some(sandbox_wf_id.as_str()))
                .cloned()
        } else {
            None
        };
        let sandbox_loading = self
            .ui_flags
            .get("wf_dry_run_loading")
            .copied()
            .unwrap_or(false);
        let sandbox_res = self.ui_values.get("wf_dry_run_result").cloned();

        let render_guide_step = |num: &'static str, label: SharedString, pal: GpuiPalette| {
            h_dir()
                .gap(px(6.0))
                .items_center()
                .child(
                    div()
                        .size(px(18.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.accent_text)
                        .tabular_nums()
                        .child(num),
                )
                .child(
                    div()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(label),
                )
        };

        let items_count_str = items.len().to_string();

        v_flex()
            .gap(px(14.0))
            // 1. 顶部「超级面板与快捷动作」零黑话呼出引导主卡
            .child(
                gradient_hero_card(pal).child(
                    v_flex()
                        .w_full()
                        .gap(px(12.0))
                        // 第一行：标题副标 + 主操作钮组
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(12.0))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w(px(240.0))
                                        .gap(px(11.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .size(px(36.0))
                                                .rounded(px(9.0))
                                                .flex_shrink_0()
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(lucide_svg("zap", 17.0).text_color(pal.accent_text)),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_start_dir()
                                                .gap(px(2.5))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_start_dir()
                                                        .text_size(px(crate::typography::TYPE_TITLE))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::t_or(
                                                            "workflows.hero_title",
                                                            "超级面板与快捷动作",
                                                            "Super Panel & Quick Actions",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_start_dir()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::t_or(
                                                            "workflows.hero_subtitle",
                                                            "选中文字、文件或空白处呼出光标旁快捷菜单，一步完成翻译、去换行、识字与常用操作",
                                                            "Summon a cursor-side menu on text, files, or blank space to translate, clean wraps, OCR, and run actions in one step",
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            std_button(
                                                "wf-open-superpanel",
                                                i18n::t_or("workflows.btn_try_panel", "体验面板", "Try Panel"),
                                                BTN_H_STANDARD,
                                            )
                                            .primary()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("sparkles"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "superPanel.show",
                                                    json!({}),
                                                    i18n::tr_zh_str("已在光标位置唤起上下文超级面板"),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            std_button(
                                                "wf-toggle-create",
                                                if self.wf_create_open {
                                                    i18n::t_or("workflows.btn_collapse_form", "收起表单", "Hide Form")
                                                } else {
                                                    i18n::t_or("workflows.btn_new_workflow", "新建动作流", "New Workflow")
                                                },
                                                BTN_H_STANDARD,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon(if self.wf_create_open { "x" } else { "plus" }))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                if this.wf_create_open {
                                                    this.wf_create_open = false;
                                                    this.ui_strings.remove("wf_editing_id");
                                                    this.ui_flags.insert("wf_duplicating_preset".into(), false);
                                                } else {
                                                    this.ui_strings.remove("wf_editing_id");
                                                    this.ui_flags.insert("wf_duplicating_preset".into(), false);
                                                    this.ui_strings
                                                        .insert("wf_draft_input".into(), this.wf_new_input.to_string());
                                                    this.ui_strings
                                                        .insert("wf_draft_output".into(), this.wf_new_output.to_string());
                                                    this.ui_values
                                                        .insert("wf_draft_steps".into(), json!([this.wf_new_step]));
                                                    this.lazy_input(super::LazyInputSlot::WfName)
                                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.lazy_input(super::LazyInputSlot::WfDesc)
                                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.wf_create_open = true;
                                                    this.scroll_main_to_top();
                                                }
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        )
                        // 第二行：显式标签「呼出快捷键」+ 录键槽 + 清空 + 同行「配置鼠标呼出」轻按钮
                        .child(
                            h_dir()
                                .w_full()
                                .pt(px(10.0))
                                .border_t_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(8.0))
                                        .child(
                                            h_dir()
                                                .gap(px(5.0))
                                                .items_center()
                                                .child(lucide_svg("keyboard", 13.5).text_color(pal.text_secondary))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::t_or(
                                                            "workflows.trigger_shortcut_label",
                                                            "呼出快捷键",
                                                            "Trigger Shortcut",
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .child(
                                                    hotkey_recorder_slot(
                                                        "wf-hk-superpanel",
                                                        super_panel_rec,
                                                        super_panel_conflict,
                                                        pal,
                                                    )
                                                    .tooltip(|w, cx| {
                                                        Tooltip::new(i18n::tr_zh_str(
                                                            "点击录制或修改「呼出超级动作面板」全局快捷键",
                                                        ))
                                                        .build(w, cx)
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if super_panel_rec {
                                                            this.cancel_hotkey_recording(cx);
                                                        } else {
                                                            this.begin_hotkey_recording("Super Panel".into(), cx);
                                                        }
                                                    }))
                                                    .child(if super_panel_rec {
                                                        sys_hotkey_recording_prompt(
                                                            i18n::t_or("workflows.recording_short", "请按键...", "Press keys..."),
                                                            pal,
                                                        )
                                                        .into_any_element()
                                                    } else if super_panel_hk.is_empty() {
                                                        sys_hotkey_empty_prompt(
                                                            i18n::t_or(
                                                                "workflows.unbound_click_to_record",
                                                                "未绑定 · 点击录制",
                                                                "Unbound · Click to record",
                                                            ),
                                                            pal,
                                                        )
                                                        .into_any_element()
                                                    } else {
                                                        kbd_combo(&super_panel_hk, pal).into_any_element()
                                                    }),
                                                ),
                                        )
                                        .when(!super_panel_hk.is_empty(), |row| {
                                            row.child(
                                                sys_flat_trash_button(
                                                    "wf-hk-superpanel-clr",
                                                    i18n::t_or("workflows.clear_shortcut_tip", "清空快捷键", "Clear shortcut"),
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.apply_hotkey_binding("Super Panel", "", cx);
                                                })),
                                            )
                                        }),
                                )
                                .child(
                                    std_button(
                                        "wf-goto-mouse-trigger",
                                        i18n::t_or("workflows.mouse_trigger_btn", "配置鼠标呼出", "Mouse Trigger"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("mouse"))
                                    .tooltip(i18n::t_or(
                                        "workflows.mouse_trigger_tooltip",
                                        "可在「鼠标手势」中将右中摇杆、中键单击或触发角设为「打开上下文超级面板」，实现划字不离鼠",
                                        "Assign middle-click, rocker gesture, or hot corner to \"Open Super Panel\" in Mouse Gestures for hands-free selection actions",
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.navigate("gesture", None, cx);
                                    })),
                                ),
                        )
                        // 第三行：极薄克制 3 步微引导条
                        .child(
                            h_dir()
                                .w_full()
                                .px(px(11.0))
                                .py(px(7.5))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(render_guide_step(
                                    "1",
                                    i18n::t_or("workflows.guide_step_1", "选中任意文字或文件", "Select any text or file"),
                                    pal,
                                ))
                                .child(lucide_svg(icon_chevron_forward(), 12.5).text_color(pal.text_muted))
                                .child(render_guide_step(
                                    "2",
                                    i18n::t_or("workflows.guide_step_2", "按快捷键或鼠标呼出面板", "Open panel via shortcut or mouse"),
                                    pal,
                                ))
                                .child(lucide_svg(icon_chevron_forward(), 12.5).text_color(pal.text_muted))
                                .child(render_guide_step(
                                    "3",
                                    i18n::t_or("workflows.guide_step_3", "点选或回车一键完成", "Click or press Enter to run"),
                                    pal,
                                )),
                        ),
                ),
            )
            // 2. PopClip / Apple Shortcuts 级「动作流实时试炼沙盒」（按需展开）
            .when_some(sandbox_wf, |col, swf| {
                let swf_id = swf.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                let raw_name = swf.get("name").and_then(Value::as_str).unwrap_or("");
                let raw_desc = swf.get("description").and_then(Value::as_str).unwrap_or("");
                let (swf_name, _) = wf_localized_preset_meta(&swf_id, raw_name, raw_desc);
                let swf_out = swf
                    .get("output")
                    .or_else(|| swf.get("outputAction"))
                    .and_then(Value::as_str)
                    .unwrap_or("copy_clipboard")
                    .to_string();
                let swf_steps: Vec<String> = swf
                    .get("steps")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();

                let res_matches = sandbox_res
                    .as_ref()
                    .and_then(|r| r.get("id").and_then(Value::as_str))
                    .map(|rid| rid == swf_id)
                    .unwrap_or(false);
                let res_ok = res_matches
                    && sandbox_res
                        .as_ref()
                        .and_then(|r| r.get("success").and_then(Value::as_bool))
                        .unwrap_or(false);
                let res_output = if res_matches {
                    sandbox_res
                        .as_ref()
                        .and_then(|r| r.get("output").and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string()
                } else {
                    String::new()
                };
                let res_error = if res_matches {
                    sandbox_res
                        .as_ref()
                        .and_then(|r| r.get("error").and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string()
                } else {
                    String::new()
                };
                let res_provider = if res_matches {
                    sandbox_res
                        .as_ref()
                        .and_then(|r| r.get("providerUsed").and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string()
                } else {
                    String::new()
                };

                let cur_raw_input = self
                    .lazy_input_value(super::LazyInputSlot::WfSampleText, cx);
                let expanded_preview = wf_expand_sample_escapes(&cur_raw_input);

                let id_rerun = swf_id.clone();
                let steps_rerun = swf_steps.clone();
                let out_rerun = swf_out.clone();
                let id_reset = swf_id.clone();
                let steps_reset = swf_steps.clone();
                let out_reset = swf_out.clone();
                let out_copy = res_output.clone();
                let out_label = workflow_token_zh(&swf_out);
                let arrow_icon = if is_rtl() { "arrow-left" } else { "arrow-right" };

                col.child(
                    elevated_card(pal)
                        .p(px(15.0))
                        .gap(px(12.0))
                        .border_color(pal.accent_border)
                        // 沙盒顶栏
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(7.0))
                                        .child(lucide_svg("sparkles", 14.5).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::t_or(
                                                    "workflows.sandbox_title",
                                                    "动作流实时试炼沙盒",
                                                    "Live Workflow Sandbox",
                                                )),
                                        )
                                        .child(status_pill(pal.accent, swf_name.clone(), pal)),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            std_button(
                                                "wf-sandbox-rerun",
                                                i18n::t_or("workflows.sandbox_rerun", "重新试跑", "Run Again"),
                                                BTN_H_COMPACT,
                                            )
                                            .primary()
                                            .disabled(sandbox_loading)
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let sample = this
                                                    .lazy_input_value(super::LazyInputSlot::WfSampleText, cx);
                                                this.trigger_workflow_dry_run(
                                                    &id_rerun,
                                                    &steps_rerun,
                                                    &out_rerun,
                                                    &sample,
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            std_button(
                                                "wf-sandbox-copy",
                                                i18n::t_or("workflows.sandbox_copy_result", "复制结果", "Copy Result"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .disabled(!res_ok || res_output.is_empty())
                                            .icon(t3k_btn_icon("copy"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !out_copy.is_empty() {
                                                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                                        out_copy.clone(),
                                                    ));
                                                    this.toast_text = Some((
                                                        i18n::t_or_str(
                                                            "workflows.sandbox_copied_toast",
                                                            "已将试跑结果复制到剪贴板",
                                                            "Copied sandbox output to clipboard",
                                                        ),
                                                        false,
                                                    ));
                                                    cx.notify();
                                                }
                                            })),
                                        )
                                        .child(
                                            std_button(
                                                "wf-sandbox-close",
                                                i18n::t_or("workflows.sandbox_close", "关闭", "Close"),
                                                BTN_H_COMPACT,
                                            )
                                            .ghost()
                                            .icon(t3k_btn_icon("x"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.remove("wf_sandbox_id");
                                                this.ui_flags.insert("wf_dry_run_loading".into(), false);
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        )
                        // 并排对比区：输入样本 -> 输出结果
                        .child(
                            div()
                                .flex()
                                .w_full()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row_dir().items_stretch())
                                .gap(px(10.0))
                                // 左栏：输入样本
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .p(px(11.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(7.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::t_or(
                                                            "workflows.sandbox_input_label",
                                                            "输入样本",
                                                            "Sample Input",
                                                        )),
                                                )
                                                .child(
                                                    std_button(
                                                        "wf-sandbox-reset-sample",
                                                        i18n::t_or(
                                                            "workflows.sandbox_reset_sample",
                                                            "填入示例",
                                                            "Load Sample",
                                                        ),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .ghost()
                                                    .icon(t3k_btn_icon("refresh-cw"))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        let sample = wf_default_sample_for_steps(&steps_reset);
                                                        this.lazy_input(super::LazyInputSlot::WfSampleText)
                                                            .update(cx, |s, cx| s.set_value(sample.to_string(), window, cx));
                                                        this.trigger_workflow_dry_run(
                                                            &id_reset,
                                                            &steps_reset,
                                                            &out_reset,
                                                            sample,
                                                            cx,
                                                        );
                                                    })),
                                                ),
                                        )
                                        .child(
                                            Input::new(self.lazy_input(super::LazyInputSlot::WfSampleText))
                                                .cleanable(true),
                                        )
                                        .when(expanded_preview.contains('\n'), |box_col| {
                                            box_col.child(
                                                div()
                                                    .w_full()
                                                    .px(px(9.0))
                                                    .py(px(7.0))
                                                    .rounded(px(6.0))
                                                    .bg(pal.surface_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(expanded_preview.clone()),
                                            )
                                        })
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "workflows.sandbox_multiline_hint",
                                                    "支持用 \\n 表示换行，实时查看合并断行与多步转换效果",
                                                    "Use \\n for line breaks to preview wrap-cleaning and multi-step output",
                                                )),
                                        ),
                                )
                                // 中间方向箭头（宽屏居中对齐）
                                .when(!is_narrow, |row| {
                                    row.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .px(px(2.0))
                                            .child(lucide_svg(arrow_icon, 16.0).text_color(pal.accent_text)),
                                    )
                                })
                                // 右栏：输出结果
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .p(px(11.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(if !sandbox_loading && res_matches && !res_ok {
                                            pal.danger
                                        } else {
                                            pal.border_subtle
                                        })
                                        .gap(px(7.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::t_or(
                                                            "workflows.sandbox_output_label",
                                                            "输出结果",
                                                            "Transformed Output",
                                                        )),
                                                )
                                                .when(!res_provider.is_empty(), |hdr| {
                                                    hdr.child(status_pill(
                                                        pal.accent,
                                                        wf_tf(
                                                            "workflows.sandbox_provider_tag",
                                                            "引擎：{{provider}}",
                                                            "Engine: {{provider}}",
                                                            &[("provider", res_provider.as_str())],
                                                        ),
                                                        pal,
                                                    ))
                                                }),
                                        )
                                        .child(if sandbox_loading {
                                            h_dir()
                                                .py(px(10.0))
                                                .gap(px(7.0))
                                                .items_center()
                                                .child(lucide_svg("loader-circle", 14.0).text_color(pal.accent_text))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::t_or(
                                                            "workflows.sandbox_running",
                                                            "正在实时处理示例文本...",
                                                            "Running workflow on sample text...",
                                                        )),
                                                )
                                                .into_any_element()
                                        } else if res_matches && !res_ok {
                                            div()
                                                .w_full()
                                                .px(px(9.0))
                                                .py(px(8.0))
                                                .rounded(px(6.0))
                                                .bg(pal.surface_elevated)
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.danger)
                                                .child(wf_friendly_dry_run_error(&res_error))
                                                .into_any_element()
                                        } else {
                                            div()
                                                .w_full()
                                                .min_h(px(44.0))
                                                .px(px(9.0))
                                                .py(px(8.0))
                                                .rounded(px(6.0))
                                                .bg(pal.surface_elevated)
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(res_output.clone())
                                                .into_any_element()
                                        })
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(wf_tf(
                                                    "workflows.sandbox_zero_side_effect",
                                                    "零剪贴板污染 · 正式触发时将执行：{{output}}",
                                                    "No clipboard changes · Live trigger output: {{output}}",
                                                    &[("output", out_label.as_str())],
                                                )),
                                        ),
                                ),
                        ),
                )
            })
            // 3. 新建 / 编辑 / 复制改写动作流表单
            .when(self.wf_create_open, |col| {
                let draft_steps_for_save = draft_steps.clone();
                let draft_input_for_save = draft_input.clone();
                let draft_output_for_save = draft_output.clone();
                let editing_id_for_save = editing_id.clone();
                let steps_len = draft_steps.len();
                let steps_len_s = steps_len.to_string();

                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(if is_editing {
                                                    i18n::t_or(
                                                        "workflows.form_edit_title",
                                                        "编辑自定义动作流",
                                                        "Edit Custom Workflow",
                                                    )
                                                } else if is_duplicating {
                                                    i18n::t_or(
                                                        "workflows.form_duplicate_title",
                                                        "基于预设复制改写",
                                                        "Customize from Preset",
                                                    )
                                                } else {
                                                    i18n::t_or(
                                                        "workflows.form_create_title",
                                                        "新建自定义动作流",
                                                        "New Custom Workflow",
                                                    )
                                                }),
                                        )
                                        .when(is_editing, |r| {
                                            r.child(status_pill(
                                                pal.accent,
                                                i18n::t_or("workflows.form_badge_edit", "编辑模式", "Editing"),
                                                pal,
                                            ))
                                        })
                                        .when(!is_editing && is_duplicating, |r| {
                                            r.child(status_pill(
                                                pal.accent,
                                                i18n::t_or("workflows.form_badge_copy", "副本草稿", "Draft Copy"),
                                                pal,
                                            ))
                                        }),
                                )
                                .child(sys_pipeline_flow_chips(&draft_preview_chips, pal)),
                        )
                        .child(
                            div()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row_dir())
                                .gap(px(10.0))
                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::WfName)).cleanable(true)))
                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::WfDesc)).cleanable(true))),
                        )
                        .child(
                            v_flex()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .gap(px(8.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .min_w(px(74.0))
                                                .flex_shrink_0()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "workflows.form_input_label",
                                                    "1. 触发场景",
                                                    "1. Trigger Context",
                                                )),
                                        )
                                        .child(
                                            h_dir().gap(px(5.0)).flex_wrap().children(input_opts.iter().map(
                                                |(val, lbl)| {
                                                    let val = *val;
                                                    let active = draft_input == val;
                                                    let v_s = val.to_string();
                                                    selectable_chip(
                                                        SharedString::from(format!("wf-in-{val}")),
                                                        lbl.clone(),
                                                        active,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.wf_new_input = val;
                                                        this.ui_strings.insert("wf_draft_input".into(), v_s.clone());
                                                        cx.notify();
                                                    }))
                                                },
                                            )),
                                        ),
                                )
                                // 多顺序处理步骤编排器
                                .child(
                                    v_flex()
                                        .gap(px(8.0))
                                        .child(
                                            h_dir()
                                                .items_center()
                                                .justify_between()
                                                .flex_wrap()
                                                .gap(px(8.0))
                                                .child(
                                                    h_dir()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_muted)
                                                                .child(wf_tf(
                                                                    "workflows.form_steps_label",
                                                                    "2. 处理步骤（共 {{count}} 步）",
                                                                    "2. Processing Steps ({{count}})",
                                                                    &[("count", steps_len_s.as_str())],
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::t_or(
                                                                    "workflows.form_steps_hint",
                                                                    "按顺序依次执行，支持自由增删与调整先后",
                                                                    "Runs top to bottom; add, remove, or reorder freely",
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    std_button(
                                                        "wf-add-step-btn",
                                                        i18n::t_or("workflows.form_add_step", "添加步骤", "Add Step"),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .flex_shrink_0()
                                                    .disabled(steps_len >= 8)
                                                    .icon(t3k_btn_icon("plus"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut steps: Vec<String> = this
                                                            .ui_values
                                                            .get("wf_draft_steps")
                                                            .and_then(Value::as_array)
                                                            .map(|arr| {
                                                                arr.iter()
                                                                    .filter_map(Value::as_str)
                                                                    .map(String::from)
                                                                    .collect()
                                                            })
                                                            .unwrap_or_else(|| vec![this.wf_new_step.to_string()]);
                                                        if steps.len() < 8 {
                                                            let next_tok = ["trim_text", "clean_newlines", "normalize_spaces", "translate"]
                                                                .iter()
                                                                .find(|cand| !steps.iter().any(|s| s == *cand))
                                                                .copied()
                                                                .unwrap_or("trim_text");
                                                            steps.push(next_tok.to_string());
                                                            this.ui_values.insert("wf_draft_steps".into(), json!(steps));
                                                            cx.notify();
                                                        }
                                                    })),
                                                ),
                                        )
                                        .children(draft_steps.iter().enumerate().map(|(s_idx, cur_step)| {
                                            let cur_step_owned = cur_step.clone();
                                            let can_remove = steps_len > 1;
                                            let can_up = s_idx > 0;
                                            let can_down = s_idx + 1 < steps_len;
                                            let idx_str = (s_idx + 1).to_string();
                                            v_flex()
                                                .p(px(10.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(6.0))
                                                .child(
                                                    h_dir()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(8.0))
                                                        .child(
                                                            h_dir()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .child(status_pill(
                                                                    pal.accent,
                                                                    wf_tf(
                                                                        "workflows.form_step_n",
                                                                        "步骤 {{index}}",
                                                                        "Step {{index}}",
                                                                        &[("index", idx_str.as_str())],
                                                                    ),
                                                                    pal,
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(pal.text_primary)
                                                                        .child(workflow_token_zh(&cur_step_owned)),
                                                                ),
                                                        )
                                                        .child(
                                                            h_dir()
                                                                .flex_shrink_0()
                                                                .gap(px(4.0))
                                                                .items_center()
                                                                .when(can_up, |r| {
                                                                    r.child(
                                                                        std_button(
                                                                            SharedString::from(format!("wf-st-up-{s_idx}")),
                                                                            i18n::tr_zh_str("上移"),
                                                                            BTN_H_COMPACT,
                                                                        )
                                                                        .ghost()
                                                                        .icon(t3k_btn_icon("arrow-up"))
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let mut steps: Vec<String> = this
                                                                                .ui_values
                                                                                .get("wf_draft_steps")
                                                                                .and_then(Value::as_array)
                                                                                .map(|arr| {
                                                                                    arr.iter()
                                                                                        .filter_map(Value::as_str)
                                                                                        .map(String::from)
                                                                                        .collect()
                                                                                })
                                                                                .unwrap_or_else(|| {
                                                                                    vec![this.wf_new_step.to_string()]
                                                                                });
                                                                            if s_idx > 0 && s_idx < steps.len() {
                                                                                steps.swap(s_idx - 1, s_idx);
                                                                                this.ui_values.insert(
                                                                                    "wf_draft_steps".into(),
                                                                                    json!(steps),
                                                                                );
                                                                                cx.notify();
                                                                            }
                                                                        })),
                                                                    )
                                                                })
                                                                .when(can_down, |r| {
                                                                    r.child(
                                                                        std_button(
                                                                            SharedString::from(format!("wf-st-dn-{s_idx}")),
                                                                            i18n::tr_zh_str("下移"),
                                                                            BTN_H_COMPACT,
                                                                        )
                                                                        .ghost()
                                                                        .icon(t3k_btn_icon("arrow-down"))
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let mut steps: Vec<String> = this
                                                                                .ui_values
                                                                                .get("wf_draft_steps")
                                                                                .and_then(Value::as_array)
                                                                                .map(|arr| {
                                                                                    arr.iter()
                                                                                        .filter_map(Value::as_str)
                                                                                        .map(String::from)
                                                                                        .collect()
                                                                                })
                                                                                .unwrap_or_else(|| {
                                                                                    vec![this.wf_new_step.to_string()]
                                                                                });
                                                                            if s_idx + 1 < steps.len() {
                                                                                steps.swap(s_idx, s_idx + 1);
                                                                                this.ui_values.insert(
                                                                                    "wf_draft_steps".into(),
                                                                                    json!(steps),
                                                                                );
                                                                                cx.notify();
                                                                            }
                                                                        })),
                                                                    )
                                                                })
                                                                .when(can_remove, |r| {
                                                                    r.child(
                                                                        sys_flat_trash_button(
                                                                            SharedString::from(format!("wf-st-rm-{s_idx}")),
                                                                            i18n::tr_zh_str("移除此步骤"),
                                                                            pal,
                                                                        )
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let mut steps: Vec<String> = this
                                                                                .ui_values
                                                                                .get("wf_draft_steps")
                                                                                .and_then(Value::as_array)
                                                                                .map(|arr| {
                                                                                    arr.iter()
                                                                                        .filter_map(Value::as_str)
                                                                                        .map(String::from)
                                                                                        .collect()
                                                                                })
                                                                                .unwrap_or_else(|| {
                                                                                    vec![this.wf_new_step.to_string()]
                                                                                });
                                                                            if steps.len() > 1 && s_idx < steps.len() {
                                                                                steps.remove(s_idx);
                                                                                this.ui_values.insert(
                                                                                    "wf_draft_steps".into(),
                                                                                    json!(steps),
                                                                                );
                                                                                cx.notify();
                                                                            }
                                                                        })),
                                                                    )
                                                                }),
                                                        ),
                                                )
                                                .child(
                                                    h_dir().gap(px(5.0)).flex_wrap().children(step_opts.iter().map(
                                                        |(val, lbl)| {
                                                            let val = *val;
                                                            let active = cur_step_owned == val;
                                                            let v_s = val.to_string();
                                                            selectable_chip(
                                                                SharedString::from(format!("wf-st-{s_idx}-{val}")),
                                                                lbl.clone(),
                                                                active,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let mut steps: Vec<String> = this
                                                                    .ui_values
                                                                    .get("wf_draft_steps")
                                                                    .and_then(Value::as_array)
                                                                    .map(|arr| {
                                                                        arr.iter()
                                                                            .filter_map(Value::as_str)
                                                                            .map(String::from)
                                                                            .collect()
                                                                    })
                                                                    .unwrap_or_else(|| {
                                                                        vec![this.wf_new_step.to_string()]
                                                                    });
                                                                if s_idx < steps.len() {
                                                                    steps[s_idx] = v_s.clone();
                                                                }
                                                                if s_idx == 0 {
                                                                    this.wf_new_step = val;
                                                                }
                                                                this.ui_values
                                                                    .insert("wf_draft_steps".into(), json!(steps));
                                                                cx.notify();
                                                            }))
                                                        },
                                                    )),
                                                )
                                        })),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .min_w(px(74.0))
                                                .flex_shrink_0()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "workflows.form_output_label",
                                                    "3. 完成输出",
                                                    "3. Output Action",
                                                )),
                                        )
                                        .children(out_opts.iter().map(|(val, lbl)| {
                                            let val = *val;
                                            let active = draft_output == val;
                                            let v_s = val.to_string();
                                            selectable_chip(
                                                SharedString::from(format!("wf-out-{val}")),
                                                lbl.clone(),
                                                active,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.wf_new_output = val;
                                                this.ui_strings.insert("wf_draft_output".into(), v_s.clone());
                                                cx.notify();
                                            }))
                                        })),
                                ),
                        )
                        .child(
                            h_dir()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    std_button("wf-create-cancel", i18n::tr_zh_str("取消"), BTN_H_STANDARD)
                                        .ghost()
                                        .flex_shrink_0()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.wf_create_open = false;
                                            this.ui_strings.remove("wf_editing_id");
                                            this.ui_flags.insert("wf_duplicating_preset".into(), false);
                                            this.lazy_input(super::LazyInputSlot::WfName)
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.lazy_input(super::LazyInputSlot::WfDesc)
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button(
                                        "wf-create-save",
                                        if is_editing {
                                            i18n::t_or("workflows.form_save_edit", "保存修改", "Save Changes")
                                        } else {
                                            i18n::t_or("workflows.form_save_new", "保存动作流", "Save Workflow")
                                        },
                                        BTN_H_STANDARD,
                                    )
                                    .primary()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("check"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let name = this
                                            .lazy_input(super::LazyInputSlot::WfName)
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if name.is_empty() {
                                            this.toast_text = Some((
                                                i18n::t_or_str(
                                                    "workflows.form_name_required",
                                                    "请先填写动作流名称",
                                                    "Please enter a workflow name",
                                                ),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let desc = this
                                            .lazy_input(super::LazyInputSlot::WfDesc)
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let editing_existing = !editing_id_for_save.is_empty();
                                        let wf_id = if editing_existing {
                                            editing_id_for_save.clone()
                                        } else {
                                            let unix_ms = SystemTime::now()
                                                .duration_since(UNIX_EPOCH)
                                                .map(|d| d.as_millis())
                                                .unwrap_or(0);
                                            format!("workflow.custom_{unix_ms}")
                                        };
                                        let existing_wf = if editing_existing {
                                            this.workflows_catalog
                                                .iter()
                                                .find(|w| w.get("id").and_then(Value::as_str) == Some(wf_id.as_str()))
                                        } else {
                                            None
                                        };
                                        let keep_enabled = existing_wf
                                            .and_then(|w| w.get("enabled").and_then(Value::as_bool))
                                            .unwrap_or(true);
                                        let keep_hotkey = existing_wf
                                            .and_then(|w| w.get("hotkey").and_then(Value::as_str))
                                            .unwrap_or("")
                                            .to_string();
                                        let payload = json!({
                                            "id": wf_id,
                                            "name": name,
                                            "description": desc,
                                            "enabled": keep_enabled,
                                            "hotkey": keep_hotkey,
                                            "input": draft_input_for_save,
                                            "steps": draft_steps_for_save,
                                            "output": draft_output_for_save,
                                            "icon": "zap"
                                        });
                                        this.lazy_input(super::LazyInputSlot::WfName)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        this.lazy_input(super::LazyInputSlot::WfDesc)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        this.ui_strings.remove("wf_editing_id");
                                        this.ui_flags.insert("wf_duplicating_preset".into(), false);
                                        this.ui_values
                                            .insert("wf_draft_steps".into(), json!([this.wf_new_step]));
                                        this.wf_create_open = false;
                                        this.invoke_host_action_and_refresh(
                                            "workflow.save",
                                            payload,
                                            if editing_existing {
                                                i18n::tr_zh_str("已更新自定义动作流")
                                            } else {
                                                i18n::tr_zh_str("已创建并保存自定义动作流")
                                            },
                                            "workflows",
                                            cx,
                                        );
                                    })),
                                ),
                        ),
                )
            })
            // 4. 全部动作流标题栏 + 轻巧「配置翻译引擎」快捷直达
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        section_heading(
                            wf_tf(
                                "workflows.list_heading",
                                "全部动作流 ({{count}})",
                                "All Workflows ({{count}})",
                                &[("count", items_count_str.as_str())],
                            ),
                            pal,
                        )
                        .text_start_dir(),
                    )
                    .child(
                        std_button(
                            "wf-goto-ocr-translate",
                            i18n::t_or(
                                "workflows.config_translate_engine",
                                "配置翻译引擎",
                                "Translation Settings",
                            ),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .flex_shrink_0()
                        .icon(t3k_btn_icon("sliders-horizontal"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate("ocr", Some("translate".to_string()), cx);
                        })),
                    ),
            )
            // 5. 平等独立绑热键的动作流列表（人话场景胶囊 + 自然语言步骤流 + 试跑对比/框选体验 + 复制改写）
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .children(items.into_iter().enumerate().map(|(idx, wf)| {
                        let id = wf.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let raw_name = wf.get("name").and_then(Value::as_str).unwrap_or("");
                        let raw_desc = wf.get("description").and_then(Value::as_str).unwrap_or("");
                        let (loc_name, loc_desc) = wf_localized_preset_meta(&id, raw_name, raw_desc);
                        let name = if loc_name.trim().is_empty() {
                            i18n::tr_zh_str("未命名动作流")
                        } else {
                            loc_name
                        };
                        let desc = loc_desc;
                        let icon_name = wf_safe_icon_name(wf.get("icon").and_then(Value::as_str).unwrap_or("zap"));
                        let enabled = wf.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                        let is_builtin = wf
                            .get("builtinPreset")
                            .and_then(Value::as_bool)
                            .unwrap_or(id.starts_with("preset."));
                        let inp_tok = wf
                            .get("input")
                            .or_else(|| wf.get("inputSource"))
                            .and_then(Value::as_str)
                            .unwrap_or("selected_text")
                            .to_string();
                        let scene_tag = wf
                            .get("sceneTag")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(inp_tok.as_str())
                            .to_string();
                        let (scene_icon, scene_label) = wf_scene_tag_meta(&scene_tag);
                        let out_tok = wf
                            .get("output")
                            .or_else(|| wf.get("outputAction"))
                            .and_then(Value::as_str)
                            .unwrap_or("copy_clipboard")
                            .to_string();
                        let all_steps: Vec<String> = wf
                            .get("steps")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(Value::as_str)
                                    .map(String::from)
                                    .collect()
                            })
                            .unwrap_or_default();

                        let is_translate_preset = wf_is_translate_inplace_preset(&id);
                        let is_capture_flow =
                            inp_tok == "region_capture" || all_steps.iter().any(|s| s == "ocr");
                        let is_sandbox_active = sandbox_wf_id == id;

                        // 行内专属热键状态（原位翻译单源对齐 Translate In-Place，其余走 workflow:<id>）
                        let inline_target = format!("workflow:{id}");
                        let (row_hk, row_hk_rec, row_hk_conflict) = if is_translate_preset {
                            let hk = if !translate_inplace_hk.is_empty() || is_ipc_connected() {
                                translate_inplace_hk.clone()
                            } else {
                                wf.get("hotkey")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string()
                            };
                            (hk, translate_inplace_rec, translate_inplace_conflict)
                        } else {
                            let registered_name = format!("Workflow: {id}");
                            let (reg_hk, reg_conflict) = read_real_hotkey(&registered_name);
                            let catalog_hk = wf
                                .get("hotkey")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let hk = if !catalog_hk.is_empty() { catalog_hk } else { reg_hk };
                            let rec = self.inline_hotkey_target.as_deref() == Some(inline_target.as_str());
                            (hk, rec, reg_conflict)
                        };

                        // 自然语言步骤流（>3 步折叠为 +{rem} 步并挂完整链路 Tooltip）
                        let mut full_chain_parts: Vec<String> = vec![workflow_token_zh(&inp_tok)];
                        for st in &all_steps {
                            full_chain_parts.push(workflow_token_zh(st));
                        }
                        full_chain_parts.push(workflow_token_zh(&out_tok));
                        let full_chain_tip = i18n::tr_zh_fmt_str(
                            "完整执行链路：{{v1}}",
                            &[("v1", &full_chain_parts.join(" -> "))],
                        );

                        let flow_el = if all_steps.len() <= 3 {
                            let chip_steps: Vec<(String, u32)> = full_chain_parts
                                .iter()
                                .map(|lbl| (lbl.clone(), pal.accent_hex))
                                .collect();
                            sys_pipeline_flow_chips(&chip_steps, pal).into_any_element()
                        } else {
                            let rem = all_steps.len() - 3;
                            let mut row = h_dir().gap(px(5.0)).items_center().flex_wrap();
                            let visible_prefix: Vec<String> = std::iter::once(workflow_token_zh(&inp_tok))
                                .chain(all_steps.iter().take(3).map(|s| workflow_token_zh(s)))
                                .collect();
                            for (pi, lbl) in visible_prefix.into_iter().enumerate() {
                                if pi > 0 {
                                    row = row.child(lucide_svg(icon_chevron_forward(), 12.0).text_color(pal.text_muted));
                                }
                                row = row.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.5))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(lbl),
                                );
                            }
                            let tip_more = full_chain_tip.clone();
                            row = row
                                .child(lucide_svg(icon_chevron_forward(), 12.0).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("wf-more-steps-{idx}")))
                                        .px(px(8.0))
                                        .py(px(2.5))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent)
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .tooltip(move |w, cx| Tooltip::new(tip_more.clone()).build(w, cx))
                                        .child(i18n::tr_zh_fmt_str("+{{rem}} 步", &[("rem", &format!("{}", rem))])),
                                )
                                .child(lucide_svg(icon_chevron_forward(), 12.0).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.5))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.wash_strong)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(workflow_token_zh(&out_tok)),
                                );
                            row.into_any_element()
                        };

                        let id_run = id.clone();
                        let name_run = name.clone();
                        let steps_run = all_steps.clone();
                        let out_run = out_tok.clone();
                        let wf_for_toggle = wf.clone();
                        let hk_for_toggle = row_hk.clone();
                        let id_del = id.clone();
                        let name_del = name.clone();
                        let id_edit = id.clone();
                        let name_edit = name.clone();
                        let desc_edit = desc.clone();
                        let inp_edit = inp_tok.clone();
                        let out_edit = out_tok.clone();
                        let steps_edit = if all_steps.is_empty() {
                            vec!["clean_newlines".to_string()]
                        } else {
                            all_steps.clone()
                        };
                        let name_dup = name.clone();
                        let desc_dup = desc.clone();
                        let inp_dup = inp_tok.clone();
                        let out_dup = out_tok.clone();
                        let steps_dup = steps_edit.clone();
                        let id_clr_hk = id.clone();
                        let name_clr_hk = name.clone();
                        let target_rec = inline_target.clone();
                        let hk_tip = if is_translate_preset {
                            i18n::t_or(
                                "workflows.translate_inplace_hotkey_tooltip",
                                "点击录制或修改原位翻译替换的全局快捷键（与全局热键一览同步）",
                                "Click to record or edit the global shortcut for In-Place Translate (synced with Global Hotkeys)",
                            )
                        } else {
                            i18n::t_or(
                                "workflows.row_hotkey_tooltip",
                                "点击为该动作流录制专属全局快捷键（Backspace 清空 · Esc 取消）",
                                "Click to record a dedicated global shortcut for this workflow (Backspace to clear · Esc to cancel)",
                            )
                        };

                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(16.0))
                            .py(px(13.0))
                            .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                            .when(is_sandbox_active, |r| r.bg(pal.surface_elevated))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            // 左侧：图标 + 标题 + 人话场景小胶囊 + 描述 + 自然语言步骤流
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(240.0))
                                    .overflow_hidden()
                                    .gap(px(5.5))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(7.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(lucide_svg(icon_name, 14.5).flex_shrink_0().text_color(pal.accent_text))
                                            .child(truncated_text_with_tooltip(
                                                SharedString::from(format!("wf-name-{idx}")),
                                                name,
                                                crate::typography::TYPE_BODY,
                                                FontWeight::SEMIBOLD,
                                                pal.text_primary,
                                            ))
                                            // 人话场景小胶囊
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .px(px(7.5))
                                                    .py(px(2.0))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent_border)
                                                    .child(lucide_svg(scene_icon, 11.5).text_color(pal.accent_text))
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.accent_text)
                                                            .child(scene_label),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(6.5))
                                                    .py(px(2.0))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(if is_builtin {
                                                        i18n::t_or("workflows.badge_builtin", "预设", "Preset")
                                                    } else {
                                                        i18n::t_or("workflows.badge_custom", "自定义", "Custom")
                                                    }),
                                            ),
                                    )
                                    .when(!desc.is_empty(), |c| {
                                        c.child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!("wf-desc-{idx}")),
                                                desc,
                                                crate::typography::TYPE_CAPTION,
                                                FontWeight::MEDIUM,
                                                pal.text_muted,
                                            )
                                            .w_full(),
                                        )
                                    })
                                    .child(flow_el),
                            )
                            // 右侧：专属快捷键录键槽 + 开关 + 试跑对比/框选体验 + 复制改写/编辑/删除
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .flex_wrap()
                                    // 行内专属快捷键录键槽
                                    .child(
                                        h_dir()
                                            .gap(px(4.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .child(
                                                        hotkey_recorder_slot(
                                                            SharedString::from(format!("wf-row-hk-{idx}")),
                                                            row_hk_rec,
                                                            row_hk_conflict,
                                                            pal,
                                                        )
                                                        .tooltip(move |w, cx| Tooltip::new(hk_tip.clone()).build(w, cx))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if is_translate_preset {
                                                                if row_hk_rec {
                                                                    this.cancel_hotkey_recording(cx);
                                                                } else {
                                                                    this.begin_hotkey_recording(
                                                                        "Translate In-Place".into(),
                                                                        cx,
                                                                    );
                                                                }
                                                            } else if row_hk_rec {
                                                                this.cancel_hotkey_recording(cx);
                                                            } else {
                                                                this.begin_inline_hotkey_recording(
                                                                    target_rec.clone(),
                                                                    false,
                                                                    cx,
                                                                );
                                                            }
                                                        }))
                                                        .child(if row_hk_rec {
                                                            sys_hotkey_recording_prompt(
                                                                i18n::t_or(
                                                                    "workflows.recording_short",
                                                                    "请按键...",
                                                                    "Press keys...",
                                                                ),
                                                                pal,
                                                            )
                                                            .into_any_element()
                                                        } else if row_hk.is_empty() {
                                                            h_dir()
                                                                .px(px(4.0))
                                                                .gap(px(4.5))
                                                                .items_center()
                                                                .child(
                                                                    lucide_svg("keyboard", 12.5)
                                                                        .text_color(pal.text_muted),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(pal.text_muted)
                                                                        .whitespace_nowrap()
                                                                        .child(i18n::t_or(
                                                                            "workflows.set_key_compact",
                                                                            "设热键",
                                                                            "Set Key",
                                                                        )),
                                                                )
                                                                .into_any_element()
                                                        } else {
                                                            kbd_combo(&row_hk, pal).into_any_element()
                                                        }),
                                                    ),
                                            )
                                            .when(!row_hk.is_empty(), |hk_row| {
                                                hk_row.child(
                                                    sys_flat_trash_button(
                                                        SharedString::from(format!("wf-row-hk-clr-{idx}")),
                                                        i18n::t_or(
                                                            "workflows.clear_workflow_hotkey_tip",
                                                            "清空该动作流快捷键",
                                                            "Clear workflow shortcut",
                                                        ),
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if is_translate_preset {
                                                            this.apply_hotkey_binding("Translate In-Place", "", cx);
                                                        } else {
                                                            for it in &mut this.workflows_catalog {
                                                                if it.get("id").and_then(Value::as_str)
                                                                    == Some(id_clr_hk.as_str())
                                                                {
                                                                    if let Some(obj) = it.as_object_mut() {
                                                                        obj.insert("hotkey".into(), json!(""));
                                                                    }
                                                                }
                                                            }
                                                            let cleared_msg = wf_tf(
                                                                "workflows.cleared_workflow_hotkey_toast",
                                                                "已清空「{{name}}」快捷键",
                                                                "Cleared shortcut for \"{{name}}\"",
                                                                &[("name", name_clr_hk.as_str())],
                                                            );
                                                            if is_ipc_connected() {
                                                                this.invoke_host_action_and_refresh(
                                                                    "workflow.setHotkey",
                                                                    json!({ "id": id_clr_hk, "hotkey": "" }),
                                                                    cleared_msg,
                                                                    "workflows",
                                                                    cx,
                                                                );
                                                            } else {
                                                                this.toast_text = Some((cleared_msg, false));
                                                                cx.notify();
                                                            }
                                                        }
                                                    })),
                                                )
                                            }),
                                    )
                                    // 启停开关
                                    .child(
                                        Switch::new(SharedString::from(format!("wf-sw-{idx}")))
                                            .checked(enabled)
                                            .on_change(cx.listener(move |this, next_en, _, cx| {
                                                let mut patched = wf_for_toggle.clone();
                                                if let Some(obj) = patched.as_object_mut() {
                                                    obj.insert("enabled".into(), json!(*next_en));
                                                    obj.insert("hotkey".into(), json!(hk_for_toggle));
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "workflow.save",
                                                    patched,
                                                    if *next_en {
                                                        i18n::tr_zh_str("已启用动作流")
                                                    } else {
                                                        i18n::tr_zh_str("已停用动作流")
                                                    },
                                                    "workflows",
                                                    cx,
                                                );
                                            })),
                                    )
                                    // 框选体验 / 试跑对比按钮
                                    .child(if is_capture_flow {
                                        std_button(
                                            SharedString::from(format!("wf-run-{idx}")),
                                            i18n::t_or("workflows.btn_try_capture", "框选体验", "Try Capture"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .disabled(!enabled)
                                        .icon(t3k_btn_icon("scan-text"))
                                        .when(!enabled, |b| {
                                            b.tooltip(i18n::t_or(
                                                "workflows.disabled_try_tip",
                                                "该动作流已停用，请先开启开关后再体验",
                                                "This workflow is disabled. Turn on the switch first to try it.",
                                            ))
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action(
                                                "workflow.execute",
                                                json!({ "id": id_run }),
                                                i18n::tr_zh_fmt_str(
                                                    "已执行动作流「{{name_run}}」",
                                                    &[("name_run", name_run.as_str())],
                                                ),
                                                cx,
                                            );
                                        }))
                                    } else {
                                        let btn = std_button(
                                            SharedString::from(format!("wf-run-{idx}")),
                                            if is_sandbox_active {
                                                i18n::t_or("workflows.btn_dry_run_active", "试跑中", "Testing")
                                            } else {
                                                i18n::t_or("workflows.btn_dry_run", "试跑对比", "Try It")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .flex_shrink_0()
                                        .disabled(!enabled)
                                        .icon(t3k_btn_icon("play"))
                                        .when(!enabled, |b| {
                                            b.tooltip(i18n::t_or(
                                                "workflows.disabled_try_tip",
                                                "该动作流已停用，请先开启开关后再体验",
                                                "This workflow is disabled. Turn on the switch first to try it.",
                                            ))
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.ui_strings.insert("wf_sandbox_id".into(), id_run.clone());
                                            let cur_sample = this
                                                .lazy_input_value(super::LazyInputSlot::WfSampleText, cx);
                                            let effective_sample = if cur_sample.trim().is_empty() {
                                                let def_s = wf_default_sample_for_steps(&steps_run).to_string();
                                                this.lazy_input(super::LazyInputSlot::WfSampleText)
                                                    .update(cx, |s, cx| s.set_value(def_s.clone(), window, cx));
                                                def_s
                                            } else {
                                                cur_sample
                                            };
                                            this.scroll_main_to_top();
                                            this.trigger_workflow_dry_run(
                                                &id_run,
                                                &steps_run,
                                                &out_run,
                                                &effective_sample,
                                                cx,
                                            );
                                        }));
                                        if is_sandbox_active {
                                            btn.primary()
                                        } else {
                                            btn.outline()
                                        }
                                    })
                                    // 内置预设：复制改写；自定义动作流：编辑 + 删除
                                    .when(is_builtin, |r| {
                                        r.child(
                                            std_button(
                                                SharedString::from(format!("wf-dup-{idx}")),
                                                i18n::t_or("workflows.btn_duplicate", "复制改写", "Duplicate"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("copy"))
                                            .tooltip(i18n::t_or(
                                                "workflows.btn_duplicate_tooltip",
                                                "复制为自定义动作流以自由修改步骤",
                                                "Duplicate as a custom workflow to freely customize steps",
                                            ))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let copy_suffix = i18n::t_or_str(
                                                    "workflows.duplicate_copy_suffix",
                                                    "副本",
                                                    "Copy",
                                                );
                                                let copy_name = format!("{name_dup} {copy_suffix}");
                                                this.ui_strings.remove("wf_editing_id");
                                                this.ui_flags.insert("wf_duplicating_preset".into(), true);
                                                this.ui_strings.insert("wf_draft_input".into(), inp_dup.clone());
                                                this.ui_strings.insert("wf_draft_output".into(), out_dup.clone());
                                                this.ui_values.insert("wf_draft_steps".into(), json!(steps_dup));
                                                this.lazy_input(super::LazyInputSlot::WfName)
                                                    .update(cx, |s, cx| s.set_value(copy_name, window, cx));
                                                let de = desc_dup.clone();
                                                this.lazy_input(super::LazyInputSlot::WfDesc)
                                                    .update(cx, |s, cx| s.set_value(de, window, cx));
                                                this.wf_create_open = true;
                                                this.scroll_main_to_top();
                                                this.toast_text = Some((
                                                    wf_tf(
                                                        "workflows.duplicate_loaded_toast",
                                                        "已基于「{{name}}」创建副本草稿，可自由增删步骤后保存",
                                                        "Duplicated \"{{name}}\" into the editor. Customize steps and save.",
                                                        &[("name", name_dup.as_str())],
                                                    ),
                                                    false,
                                                ));
                                                cx.notify();
                                            })),
                                        )
                                    })
                                    .when(!is_builtin, |r| {
                                        r.child(
                                            std_button(
                                                SharedString::from(format!("wf-edit-{idx}")),
                                                i18n::tr_zh_str("编辑"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("pencil"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ui_strings.insert("wf_editing_id".into(), id_edit.clone());
                                                this.ui_flags.insert("wf_duplicating_preset".into(), false);
                                                this.ui_strings.insert("wf_draft_input".into(), inp_edit.clone());
                                                this.ui_strings.insert("wf_draft_output".into(), out_edit.clone());
                                                this.ui_values.insert("wf_draft_steps".into(), json!(steps_edit));
                                                let ne = name_edit.clone();
                                                let de = desc_edit.clone();
                                                this.lazy_input(super::LazyInputSlot::WfName)
                                                    .update(cx, |s, cx| s.set_value(ne, window, cx));
                                                this.lazy_input(super::LazyInputSlot::WfDesc)
                                                    .update(cx, |s, cx| s.set_value(de, window, cx));
                                                this.wf_create_open = true;
                                                this.scroll_main_to_top();
                                                this.toast_text = Some((
                                                    i18n::tr_zh_fmt_str(
                                                        "已载入动作流「{{name_edit}}」，修改后点击「保存修改」生效",
                                                        &[("name_edit", name_edit.as_str())],
                                                    ),
                                                    false,
                                                ));
                                                cx.notify();
                                            })),
                                        )
                                    })
                                    .when(!is_builtin, |r| {
                                        r.child(
                                            sys_flat_trash_button(
                                                SharedString::from(format!("wf-del-{idx}")),
                                                i18n::tr_zh_str("删除自定义动作流"),
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_confirm_modal(
                                                    i18n::tr_zh_str("确认删除自定义动作流"),
                                                    i18n::tr_zh_fmt_str(
                                                        "确定要永久删除自定义动作流「{{name_del}}」吗？删除后将立即从上下文超级面板中移除，无法撤销。",
                                                        &[("name_del", name_del.as_str())],
                                                    ),
                                                    i18n::tr_zh_str("确认删除"),
                                                    true,
                                                    "workflow.delete",
                                                    json!({ "id": id_del }),
                                                    i18n::tr_zh_fmt_str(
                                                        "已删除自定义动作流「{{name_del}}」",
                                                        &[("name_del", name_del.as_str())],
                                                    ),
                                                    "workflows",
                                                    cx,
                                                );
                                            })),
                                        )
                                    }),
                            )
                    })),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 6. 性能与内存治理工作台 (performance) — 紧凑遥测与单行画像 + 双模策略与阈值 + 折叠 22 项矩阵
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_performance_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hw = self.perf_profile.get("hardware");
        let budgets = self.perf_profile.get("budgets");

        let mem_tier_raw = hw.and_then(|h| h.get("memoryTier")).and_then(Value::as_str).unwrap_or("standard");
        let total_gb = hw.and_then(|h| h.get("totalMemoryGB")).and_then(Value::as_f64).unwrap_or(0.0);
        let storage_raw = hw.and_then(|h| h.get("storageType")).and_then(Value::as_str).unwrap_or("ssd");
        let app_data_hdd = hw.and_then(|h| h.get("appDataOnHdd")).and_then(Value::as_bool).unwrap_or(false);
        let os_raw = hw.and_then(|h| h.get("osGeneration")).and_then(Value::as_str).unwrap_or("win11");
        let is_remote = hw.and_then(|h| h.get("isRemoteSession")).and_then(Value::as_bool).unwrap_or(false);
        let gpu_cls_raw = hw.and_then(|h| h.get("gpuClass")).and_then(Value::as_str).unwrap_or("integrated");
        let vram_mb = hw.and_then(|h| h.get("dedicatedVramMB")).and_then(Value::as_u64).unwrap_or(0);

        let pin_budget_mb = budgets.and_then(|b| b.get("pinHotPixelBudgetMB")).and_then(Value::as_u64).unwrap_or(96);
        let hist_budget_mb = budgets.and_then(|b| b.get("captureHistoryMaxMemoryMB")).and_then(Value::as_u64).unwrap_or(64);
        let ocr_idle_sec = budgets.and_then(|b| b.get("ocrWorkerIdleExitSec")).and_then(Value::as_u64).unwrap_or(180);
        let clip_idle_min = budgets.and_then(|b| b.get("clipboardIdleDestroyMin")).and_then(Value::as_u64).unwrap_or(15);
        let idle_ws_mb = budgets.and_then(|b| b.get("idlePrivateWsWatermarkMB")).and_then(Value::as_u64).unwrap_or(64);
        let hdd_guard = budgets.and_then(|b| b.get("hddPagefileGuardActive")).and_then(Value::as_bool).unwrap_or(false);
        let inpaint_dml = budgets.and_then(|b| b.get("inpaintUseDirectMlGpu")).and_then(Value::as_bool).unwrap_or(true);
        let inpaint_side = budgets.and_then(|b| b.get("inpaintMaxInferSide")).and_then(Value::as_u64).unwrap_or(1024);
        let reduced_gpu = hw
            .and_then(|h| {
                h.get("reducedGpuEffects")
                    .or_else(|| h.get("reducedWebViewGpuEffects"))
            })
            .and_then(Value::as_bool)
            .unwrap_or(is_remote);

        // 实时读取后端 perf_profile["budgets"] 下发的 GPUI 四级内存治理阈值（SSD / HDD 双档）
        let gpui_idle_exit_ssd_sec = budgets
            .and_then(|b| b.get("gpuiIdleExitSsdSec"))
            .and_then(Value::as_u64)
            .unwrap_or(45);
        let gpui_idle_exit_hdd_sec = budgets
            .and_then(|b| b.get("gpuiIdleExitHddSec"))
            .and_then(Value::as_u64)
            .unwrap_or(600);
        let gpui_popup_destroy_ssd_sec = budgets
            .and_then(|b| b.get("gpuiPopupIdleDestroySsdSec"))
            .and_then(Value::as_u64)
            .unwrap_or(45);
        let gpui_popup_destroy_hdd_sec = budgets
            .and_then(|b| b.get("gpuiPopupIdleDestroyHddSec"))
            .and_then(Value::as_u64)
            .unwrap_or(120);
        let gpui_search_destroy_ssd_sec = budgets
            .and_then(|b| b.get("gpuiSearchIdleDestroySsdSec"))
            .and_then(Value::as_u64)
            .unwrap_or(180);
        let gpui_search_destroy_hdd_sec = budgets
            .and_then(|b| b.get("gpuiSearchIdleDestroyHddSec"))
            .and_then(Value::as_u64)
            .unwrap_or(600);
        let gpui_ql_destroy_ssd_sec = budgets
            .and_then(|b| b.get("gpuiQuickLookIdleDestroySsdSec"))
            .and_then(Value::as_u64)
            .unwrap_or(60);
        let gpui_ql_destroy_hdd_sec = budgets
            .and_then(|b| b.get("gpuiQuickLookIdleDestroyHddSec"))
            .and_then(Value::as_u64)
            .unwrap_or(180);

        // 实时联动用户设置域（严格对齐 search.memoryMode 真实后端协议：full_resident / idle_trim / idle_stop）
        let search_dom = self.domains.get("search");
        let search_mem_mode = search_dom
            .and_then(|s| s.get("memoryMode"))
            .and_then(Value::as_str)
            .unwrap_or("idle_trim");
        let search_idle_trim_min = search_dom
            .and_then(|s| s.get("idleTrimMinutes"))
            .and_then(Value::as_u64)
            .filter(|v| *v > 0)
            .unwrap_or(2);
        let search_idle_stop_min = search_dom
            .and_then(|s| s.get("idleStopMinutes"))
            .and_then(Value::as_u64)
            .filter(|v| *v > 0)
            .unwrap_or(30);
        let search_mem_zh = match search_mem_mode {
            "full_resident" | "resident" | "full" => i18n::tr_zh_str("全量常驻"),
            "idle_stop" | "stop" => i18n::tr_zh_fmt_str("闲置 {{search_idle_stop_min}} 分钟停服", &[("search_idle_stop_min", &format!("{}", search_idle_stop_min))]),
            _ => i18n::tr_zh_fmt_str("闲置 {{search_idle_trim_min}} 分钟收缩", &[("search_idle_trim_min", &format!("{}", search_idle_trim_min))]),
        };
        let search_resident = search_dom
            .and_then(|s| s.get("keepWindowResident"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let wm_enabled = self
            .domains
            .get("window_manager")
            .and_then(|w| w.get("enabled").or_else(|| w.pointer("/settings/enabled")))
            .and_then(Value::as_bool)
            .unwrap_or(self.wm_enabled);

        // 单行极简 4 维跨硬件自适应画像文案
        let mem_tier_short = match mem_tier_raw.to_ascii_lowercase().as_str() {
            "low" | "constrained" | "compact" => i18n::t_or_str("", "紧凑档", "Compact"),
            "high" | "high_capacity" | "highcapacity" | "abundant" => {
                i18n::t_or_str("", "充裕档", "High")
            }
            _ => i18n::t_or_str("", "均衡档", "Balanced"),
        };
        let mem_hw_label = if total_gb > 0.0 {
            fmt_bilingual(
                "{{gb}} GB RAM · {{tier}}",
                "{{gb}} GB RAM · {{tier}}",
                &[
                    ("gb", &format!("{total_gb:.0}")),
                    ("tier", &mem_tier_short),
                ],
            )
        } else {
            match mem_tier_raw.to_ascii_lowercase().as_str() {
                "low" | "constrained" | "compact" => i18n::tr_zh_str("低内存保守档"),
                "high" | "high_capacity" | "highcapacity" | "abundant" => i18n::tr_zh_str("高容量充裕档"),
                _ => i18n::tr_zh_str("均衡自适应档"),
            }
        };
        let storage_hw_label = match storage_raw.to_ascii_lowercase().as_str() {
            "hdd" | "mechanical" => i18n::t_or_str("", "机械盘 HDD · 防抖护栏", "HDD · Guard Active"),
            "nvme" if app_data_hdd => i18n::t_or_str("", "固态盘 NVMe · 数据盘 HDD 护栏", "NVMe · Data on HDD"),
            "nvme" => i18n::t_or_str("", "固态盘 NVMe", "NVMe SSD"),
            _ if app_data_hdd || hdd_guard => i18n::t_or_str("", "机械盘防抖护栏已激活", "HDD Guard Active"),
            _ => i18n::t_or_str("", "固态盘 SSD", "SSD"),
        };
        let os_zh = match os_raw.to_ascii_lowercase().as_str() {
            "win10" => "Windows 10".to_string(),
            "win11" => "Windows 11".to_string(),
            "server" => "Windows Server".to_string(),
            _ => i18n::tr_zh_str("Windows 桌面环境"),
        };
        let os_hw_label = if is_remote {
            fmt_bilingual("{{os}} · 远程降效", "{{os}} · RDP Lite", &[("os", &os_zh)])
        } else if reduced_gpu {
            fmt_bilingual("{{os}} · 轻量合成", "{{os}} · Lite GPU", &[("os", &os_zh)])
        } else if os_raw.eq_ignore_ascii_case("win11") {
            fmt_bilingual("{{os}} 原生圆角", "{{os}} Native DWM", &[("os", &os_zh)])
        } else {
            os_zh
        };
        let gpu_hw_label = match gpu_cls_raw.to_ascii_lowercase().as_str() {
            "discrete" | "dedicated" => {
                if inpaint_dml {
                    if vram_mb > 0 {
                        fmt_bilingual(
                            "独显 DirectML 加速 ({{gb}} GB)",
                            "Discrete DirectML ({{gb}} GB)",
                            &[("gb", &format!("{:.0}", vram_mb as f64 / 1024.0))],
                        )
                    } else {
                        i18n::t_or_str("", "独显 DirectML 加速", "Discrete DirectML")
                    }
                } else {
                    fmt_bilingual(
                        "独显 · CPU 推理 ≤{{side}}px",
                        "Discrete · CPU ≤{{side}}px",
                        &[("side", &inpaint_side.to_string())],
                    )
                }
            }
            "software" | "warp" | "cpu" => fmt_bilingual(
                "软件渲染 · CPU ≤{{side}}px",
                "Software · CPU ≤{{side}}px",
                &[("side", &inpaint_side.to_string())],
            ),
            _ => {
                if inpaint_dml {
                    i18n::t_or_str("", "核显 DirectML 加速", "iGPU DirectML")
                } else {
                    fmt_bilingual(
                        "核显 · CPU 推理 ≤{{side}}px",
                        "iGPU · CPU ≤{{side}}px",
                        &[("side", &inpaint_side.to_string())],
                    )
                }
            }
        };
        let gpu_hw_tip = {
            let adapter = self.diag.gpu.primary_adapter_name.trim();
            let path = if inpaint_dml {
                format!("DirectML ≤{inpaint_side}px")
            } else {
                format!("CPU ≤{inpaint_side}px")
            };
            if adapter.is_empty() {
                path
            } else {
                format!("{adapter} · {path}")
            }
        };

        let host_ws = self
            .perf_metrics
            .get("privateMemoryMB")
            .or_else(|| self.perf_metrics.get("memoryMB"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let cpu_pct = self
            .perf_metrics
            .get("cpuUsage")
            .or_else(|| self.perf_metrics.get("cpuPercent"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let gpui_ws = current_working_set_mb();
        let host_mem_tier = match mem_tier_raw.to_ascii_lowercase().as_str() {
            "constrained" | "low" => crate::memory_governor::MemoryTier::Constrained,
            "high" | "high_capacity" | "workstation" => {
                crate::memory_governor::MemoryTier::HighCapacity
            }
            "balanced" | "standard" => {
                if total_gb > 0.0 {
                    crate::memory_governor::MemoryTier::from_total_phys_bytes(
                        (total_gb * 1024.0 * 1024.0 * 1024.0) as u64,
                    )
                } else {
                    crate::memory_governor::detect_host_memory_tier()
                }
            }
            _ => crate::memory_governor::detect_host_memory_tier(),
        };
        let recommended_policy =
            crate::memory_governor::GpuiMemoryPolicy::default_for_tier(host_mem_tier);
        let recommend_warm_standby =
            recommended_policy == crate::memory_governor::GpuiMemoryPolicy::WarmStandby;
        let tier_recommend_summary = match host_mem_tier {
            crate::memory_governor::MemoryTier::Constrained => {
                i18n::tr_zh_str("当前主机为紧凑内存档 (<=10 GB) · 推荐「智能退场归零」以极致压缩后台内存，亦支持随时切至热待命")
            }
            crate::memory_governor::MemoryTier::Balanced => {
                i18n::tr_zh_str("当前主机为均衡内存档 (16–24 GB) · 推荐「极速热待命」以 ~10–18 MB 换取托盘与设置永久 15ms 瞬弹，也可随时切回自动归零")
            }
            crate::memory_governor::MemoryTier::HighCapacity => {
                i18n::tr_zh_str("当前主机为充裕内存档 (>=28 GB) · 推荐「极速热待命」常驻空壳永久 15ms 瞬弹，也可按需切回自动归零")
            }
        };
        let gpui_mem_policy = self
            .domains
            .get("general")
            .and_then(|v| v.get("gpuiMemoryPolicy"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.perf_profile
                    .get("budgets")
                    .and_then(|b| b.get("gpuiMemoryPolicy"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or(recommended_policy.as_str())
            .to_string();
        let is_warm_standby = gpui_mem_policy == "warm_standby";
        let use_hdd_tier = hdd_guard || app_data_hdd;
        let eff_idle_exit_sec = if use_hdd_tier { gpui_idle_exit_hdd_sec } else { gpui_idle_exit_ssd_sec };
        let eff_popup_destroy_sec = if use_hdd_tier { gpui_popup_destroy_hdd_sec } else { gpui_popup_destroy_ssd_sec };
        let eff_search_destroy_sec = if use_hdd_tier { gpui_search_destroy_hdd_sec } else { gpui_search_destroy_ssd_sec };
        let eff_ql_destroy_sec = if use_hdd_tier { gpui_ql_destroy_hdd_sec } else { gpui_ql_destroy_ssd_sec };
        let gpui_exit_hint = i18n::tr_zh_fmt_str("{{time}}自动归零", &[("time", &format!("{}", format_duration_zh(eff_idle_exit_sec)))]);
        let popup_destroy_hint = format_duration_zh(eff_popup_destroy_sec);
        let search_gpui_destroy_hint = format_duration_zh(eff_search_destroy_sec);
        let ql_gpui_destroy_hint = format_duration_zh(eff_ql_destroy_sec);

        // 22 项 6 大架构层级透明治理策略模型
        struct PerfPolicyItem {
            layer: &'static str,
            mech: &'static str, // "on_demand" | "budget_cap" | "release_on_close" | "idle_reclaim" | "kernel_guard"
            title: String,
            desc: String,
            param_badge: String,
            nav_target: Option<(&'static str, &'static str, String)>, // (page_id, sub_tab, btn_label)
        }

        let policies: Vec<PerfPolicyItem> = vec![
            // 层级 1 · 核心引擎与窗口壳层 (4)
            PerfPolicyItem {
                layer: "core",
                mech: "idle_reclaim",
                title: i18n::tr_zh_str("GPUI 0.3 全窗归零自动退场 / 极速热待命"),
                desc: if is_warm_standby {
                    i18n::tr_zh_str("当前为「极速热待命」模式：所有窗口关闭后销毁显存帧缓冲并修剪工作集，仅留空壳宿主换取 <35ms 瞬开")
                } else {
                    i18n::tr_zh_fmt_str("当前为「智能退场归零」模式：全部窗口关闭并静置后自动优雅退场（{{gpui_exit_hint}}），后台界面内存归 0.0 MB", &[("gpui_exit_hint", &format!("{}", gpui_exit_hint))])
                },
                param_badge: if is_warm_standby {
                    i18n::tr_zh_str("热待命 · <35ms")
                } else {
                    format!("{gpui_exit_hint} · 0 MB")
                },
                nav_target: None,
            },
            PerfPolicyItem {
                layer: "core",
                mech: "release_on_close",
                title: i18n::tr_zh_str("浮窗 SwapChain 精准销毁与重图瞬释"),
                desc: i18n::tr_zh_fmt_str("托盘与超级面板隐藏 {{popup_destroy_hint}} 后自动销毁 D3D11 SwapChain；离开截图历史或隐藏搜索后分层温瘦身并按需释放纹理（当前宿主：{{gpui_ws}} MB）", &[("popup_destroy_hint", &format!("{}", popup_destroy_hint)), ("gpui_ws", &format!("{:.1}", gpui_ws))]),
                param_badge: i18n::tr_zh_fmt_str("浮窗 {{popup_destroy_hint}} 销毁", &[("popup_destroy_hint", &format!("{}", popup_destroy_hint))]),
                nav_target: Some(("general", "", i18n::tr_zh_str("渲染引擎"))),
            },
            PerfPolicyItem {
                layer: "core",
                mech: "idle_reclaim",
                title: i18n::tr_zh_str("主引擎空闲物理工作集冷路径修剪"),
                desc: i18n::tr_zh_fmt_str("当核心后台私有工作集高于 {{idle_ws_mb}} MB 且处于完全闲置窗口期时，柔和归还冗余页帧给操作系统", &[("idle_ws_mb", &format!("{}", idle_ws_mb))]),
                param_badge: i18n::tr_zh_fmt_str("水位 {{idle_ws_mb}} MB", &[("idle_ws_mb", &format!("{}", idle_ws_mb))]),
                nav_target: None,
            },
            PerfPolicyItem {
                layer: "core",
                mech: "kernel_guard",
                title: i18n::tr_zh_str("机械硬盘与远程桌面防抖护栏"),
                desc: if hdd_guard || app_data_hdd {
                    i18n::tr_zh_str("检测到机械硬盘介质：自动抑制高频页面文件换入换出与非必要特效，防止磁盘 I/O 卡顿")
                } else if is_remote || reduced_gpu {
                    i18n::tr_zh_str("检测到远程桌面或降效环境：自动降效动画与透明合成，优先保障远程帧率与带宽")
                } else {
                    i18n::tr_zh_str("当前为本地高速固态盘环境：自动启用全速直通管线，仍保留异常水位保护")
                },
                param_badge: if hdd_guard {
                    i18n::tr_zh_str("HDD 护栏激活")
                } else if is_remote || reduced_gpu {
                    i18n::tr_zh_str("GPU 降效保护")
                } else {
                    i18n::tr_zh_str("SSD 全速直通")
                },
                nav_target: None,
            },
            // 层级 2 · 全局搜索与文件增强 (4)
            PerfPolicyItem {
                layer: "search_files",
                mech: "on_demand",
                title: i18n::tr_zh_str("搜索服务 DEMAND_START 按需冷启"),
                desc: i18n::tr_zh_fmt_str("开机与常规驻留绝不自启搜索服务，仅在显式呼出搜索时按需启动；当前索引内存治理策略：{{search_mem_zh}}", &[("search_mem_zh", &format!("{}", search_mem_zh))]),
                param_badge: i18n::tr_zh_fmt_str("按需启动 · {{search_mem_zh}}", &[("search_mem_zh", &format!("{}", search_mem_zh))]),
                nav_target: Some(("search", "service", i18n::tr_zh_str("搜索设置"))),
            },
            PerfPolicyItem {
                layer: "search_files",
                mech: "idle_reclaim",
                title: i18n::tr_zh_str("搜索窗口驻留与闲置释放策略"),
                desc: if search_resident {
                    i18n::tr_zh_str("已开启窗口热驻留：毫秒级瞬时弹出，隐藏时仅释放图标与结果缓存，保留窗口壳体")
                } else {
                    i18n::tr_zh_fmt_str("搜索窗口隐藏时立即卸下图标纹理，静置 {{search_gpui_destroy_hint}} 后销毁 GPU 帧缓冲（GPUI 重建仅 ~30ms）", &[("search_gpui_destroy_hint", &format!("{}", search_gpui_destroy_hint))])
                },
                param_badge: if search_resident {
                    i18n::tr_zh_str("热驻留开启")
                } else {
                    i18n::tr_zh_fmt_str("{{search_gpui_destroy_hint}} 销毁", &[("search_gpui_destroy_hint", &format!("{}", search_gpui_destroy_hint))])
                },
                nav_target: Some(("search", "service", i18n::tr_zh_str("窗口策略"))),
            },
            PerfPolicyItem {
                layer: "search_files",
                mech: "release_on_close",
                title: i18n::tr_zh_str("QuickLook 空格快速预览即用即释"),
                desc: i18n::tr_zh_fmt_str("按空格瞬间按需解码预览目标，关闭悬浮预览窗后立即释放解码缓冲，静置 {{ql_gpui_destroy_hint}} 销毁 GPU 渲染实例", &[("ql_gpui_destroy_hint", &format!("{}", ql_gpui_destroy_hint))]),
                param_badge: i18n::tr_zh_fmt_str("静置 {{ql_gpui_destroy_hint}} 销毁", &[("ql_gpui_destroy_hint", &format!("{}", ql_gpui_destroy_hint))]),
                nav_target: Some(("plugins", "", i18n::tr_zh_str("模块管理"))),
            },
            PerfPolicyItem {
                layer: "search_files",
                mech: "on_demand",
                title: i18n::tr_zh_str("文件对话框助手惰性挂载"),
                desc: i18n::tr_zh_str("仅在检测到标准 Windows 打开/保存文件对话框时按需挂载收藏导航栏，平时零 UI 负载"),
                param_badge: i18n::tr_zh_str("事件按需触发"),
                nav_target: Some(("dialog_enhancer", "", i18n::tr_zh_str("对话框助手"))),
            },
            // 层级 3 · 截图、贴图、历史与录屏 (5)
            PerfPolicyItem {
                layer: "capture_media",
                mech: "budget_cap",
                title: i18n::tr_zh_str("桌面贴图热像素内存硬上限"),
                desc: i18n::tr_zh_fmt_str("超过 {{pin_budget_mb}} MB 像素预算的冷贴图自动分级降载压缩，避免多张 4K 贴图撑爆内存", &[("pin_budget_mb", &format!("{}", pin_budget_mb))]),
                param_badge: i18n::tr_zh_fmt_str("上限 {{pin_budget_mb}} MB", &[("pin_budget_mb", &format!("{}", pin_budget_mb))]),
                nav_target: Some(("capture", "pin_region", i18n::tr_zh_str("贴图设置"))),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "budget_cap",
                title: i18n::tr_zh_str("截图历史缓存与缩略图封顶"),
                desc: i18n::tr_zh_fmt_str("内存热缓存严格限制在 {{hist_budget_mb}} MB 以内，历史大图按需从本地磁盘流式读取", &[("hist_budget_mb", &format!("{}", hist_budget_mb))]),
                param_badge: i18n::tr_zh_fmt_str("上限 {{hist_budget_mb}} MB", &[("hist_budget_mb", &format!("{}", hist_budget_mb))]),
                nav_target: Some(("history", "", i18n::tr_zh_str("截图历史"))),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "release_on_close",
                title: i18n::tr_zh_str("截图标注画布与 DIB 退场即释"),
                desc: i18n::tr_zh_str("每次截图完成或取消后立即销毁 Direct2D 渲染目标、屏幕快照位图与标注撤销栈"),
                param_badge: i18n::tr_zh_str("退场冷修剪"),
                nav_target: Some(("capture", "screenshot", i18n::tr_zh_str("截图设置"))),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "release_on_close",
                title: i18n::tr_zh_str("演播室录屏编码缓冲区回收"),
                desc: i18n::tr_zh_str("仅在录屏期间分配 WGC 帧队列与硬件编码缓冲，停止录制写盘完成后全额回收显存与内存"),
                param_badge: i18n::tr_zh_str("停录全量回收"),
                nav_target: Some(("capture", "recording", i18n::tr_zh_str("录屏设置"))),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "budget_cap",
                title: i18n::tr_zh_str("Picasa 看图器按需解码与预取限额"),
                desc: i18n::tr_zh_str("独立轻量进程运行，仅缓存当前及邻近少量图片帧，退出看图器瞬间归还全部内存"),
                param_badge: i18n::tr_zh_str("独立即退进程"),
                nav_target: Some(("picasa_viewer", "", i18n::tr_zh_str("看图器设置"))),
            },
            // 层级 4 · 离线 AI、OCR 与图像修复 (3)
            PerfPolicyItem {
                layer: "ai_ocr",
                mech: "on_demand",
                title: i18n::tr_zh_str("离线 PP-OCR 独立推理进程按需启停"),
                desc: i18n::tr_zh_fmt_str("首次识字时才加载 ONNX 推理子进程；连续 {{ocr_idle_sec}} 秒无识字请求自动优雅退出，释放数百 MB 模型内存", &[("ocr_idle_sec", &format!("{}", ocr_idle_sec))]),
                param_badge: i18n::tr_zh_fmt_str("{{ocr_idle_sec}} 秒自动退出", &[("ocr_idle_sec", &format!("{}", ocr_idle_sec))]),
                nav_target: Some(("ocr", "recognize", i18n::tr_zh_str("OCR 设置"))),
            },
            PerfPolicyItem {
                layer: "ai_ocr",
                mech: "budget_cap",
                title: i18n::tr_zh_str("MI-GAN 智能消除推理分辨率与 DirectML 预算"),
                desc: i18n::tr_zh_fmt_str("根据本机显卡显存自动决策推理通道：{{path}}，最大推理边长封顶 {{inpaint_side}} px 防显存溢出", &[("path", &format!("{}", if inpaint_dml { i18n::tr_zh_str("DirectML GPU 硬件加速") } else { i18n::tr_zh_str("CPU 稳态回退模式") })), ("inpaint_side", &format!("{}", inpaint_side))]),
                param_badge: format!("{} · ≤{inpaint_side}px", if inpaint_dml { "DirectML" } else { "CPU" }),
                nav_target: Some(("ocr", "recognize", i18n::tr_zh_str("智能消除"))),
            },
            PerfPolicyItem {
                layer: "ai_ocr",
                mech: "idle_reclaim",
                title: i18n::tr_zh_str("划词翻译与语言会话冷释放"),
                desc: i18n::tr_zh_str("仅在翻译动作触发时建立上下文连接与悬浮窗，无交互一段时间后自动释放会话资源"),
                param_badge: i18n::tr_zh_str("按需冷释放"),
                nav_target: Some(("ocr", "translate", i18n::tr_zh_str("翻译设置"))),
            },
            // 层级 5 · 剪贴板、待办与动作流 (3)
            PerfPolicyItem {
                layer: "productivity",
                mech: "idle_reclaim",
                title: i18n::tr_zh_str("历史剪贴板浮窗闲置销毁"),
                desc: i18n::tr_zh_fmt_str("主列表按需分页读取 SQLite；弹窗关闭并静置 {{clip_idle_min}} 分钟后自动销毁视图渲染实例", &[("clip_idle_min", &format!("{}", clip_idle_min))]),
                param_badge: i18n::tr_zh_fmt_str("{{clip_idle_min}} 分钟销毁", &[("clip_idle_min", &format!("{}", clip_idle_min))]),
                nav_target: Some(("clipboard", "", i18n::tr_zh_str("剪贴板设置"))),
            },
            PerfPolicyItem {
                layer: "productivity",
                mech: "budget_cap",
                title: i18n::tr_zh_str("待办清单纯原生本地引擎与已完成虚拟折叠"),
                desc: i18n::tr_zh_str("GPUI 0.3 原生窗口直连零依赖本地持久化存储，千条已完成任务默认折叠并按需分段渲染，关窗即释显存"),
                param_badge: i18n::tr_zh_str("原生 + 折叠渲染"),
                nav_target: Some(("todo", "", i18n::tr_zh_str("待办设置"))),
            },
            PerfPolicyItem {
                layer: "productivity",
                mech: "release_on_close",
                title: i18n::tr_zh_str("动作流与超级面板瞬时唤醒即释"),
                desc: i18n::tr_zh_str("动作流管道与上下文超级面板执行完成后立即回收临时文本与图像上下文缓冲区"),
                param_badge: i18n::tr_zh_str("执行完即释"),
                nav_target: Some(("workflows", "", i18n::tr_zh_str("动作流"))),
            },
            // 层级 6 · 输入钩子、窗口管理与演示浮层 (3)
            PerfPolicyItem {
                layer: "input_overlay",
                mech: "on_demand",
                title: i18n::tr_zh_str("窗口管理 WindowKit 子进程按需托管"),
                desc: if wm_enabled {
                    if self.wm_running && self.wm_pid > 0 {
                        i18n::tr_zh_fmt_str("已启用 WindowKit 独立轻量代理（PID {{v1}}），仅在拖拽吸附与工作区切换时响应", &[("v1", &format!("{}", self.wm_pid))])
                    } else {
                        i18n::tr_zh_str("已启用 WindowKit 独立轻量代理，仅在拖拽吸附与工作区切换时响应")
                    }
                } else {
                    i18n::tr_zh_str("当前已停用 WindowKit，后台零子进程、零内存与零钩子开销")
                },
                param_badge: if !wm_enabled {
                    i18n::tr_zh_str("已停用 · 0 MB")
                } else if self.wm_running && self.wm_ram_mb > 0.0 {
                    i18n::tr_zh_fmt_str("运行中 · {{size}} MB", &[("size", &format!("{:.1}", self.wm_ram_mb))])
                } else if self.wm_running {
                    i18n::tr_zh_str("独立轻代理运行")
                } else {
                    i18n::tr_zh_str("按需待机")
                },
                nav_target: Some(("window_manager", "", i18n::tr_zh_str("窗口管理"))),
            },
            PerfPolicyItem {
                layer: "input_overlay",
                mech: "kernel_guard",
                title: i18n::tr_zh_str("热路径零修剪防微卡顿铁律"),
                desc: i18n::tr_zh_str("1000Hz 鼠标钩子、手势追踪、打字连击与 60FPS 动画期间严禁调用工作集修剪，彻底杜绝软缺页掉帧"),
                param_badge: i18n::tr_zh_str("热路径零中断"),
                nav_target: Some(("gesture", "", i18n::tr_zh_str("手势设置"))),
            },
            PerfPolicyItem {
                layer: "input_overlay",
                mech: "kernel_guard",
                title: i18n::tr_zh_str("演示特效局部最小包围盒渲染"),
                desc: i18n::tr_zh_str("水波纹、流光轨迹与划线仅按活跃元素动态分配 100–300px 微型浮层，减少 99% GPU 合成并避让专注助手"),
                param_badge: i18n::tr_zh_str("微视口合成"),
                nav_target: Some(("spotlight", "", i18n::tr_zh_str("特效设置"))),
            },
        ];

        let mech_filter = self
            .ui_strings
            .get("perf_mech_filter")
            .cloned()
            .unwrap_or_else(|| "all".to_string());

        let count_mech = |m: &str| -> usize {
            if m == "all" {
                policies.len()
            } else {
                policies.iter().filter(|p| p.mech == m).count()
            }
        };

        let mech_pills = [
            ("all", i18n::tr_zh_str("全部策略")),
            ("on_demand", i18n::tr_zh_str("按需启动")),
            ("budget_cap", i18n::tr_zh_str("预算封顶")),
            ("release_on_close", i18n::tr_zh_str("即用即释")),
            ("idle_reclaim", i18n::tr_zh_str("定时回收")),
            ("kernel_guard", i18n::tr_zh_str("内核护栏")),
        ];

        let mech_meta = |m: &str| -> (String, Hsla) {
            match m {
                "on_demand" => (i18n::tr_zh_str("按需启动"), pal.accent),
                "budget_cap" => (i18n::tr_zh_str("预算封顶"), pal.warning),
                "release_on_close" => (i18n::tr_zh_str("即用即释"), pal.success),
                "idle_reclaim" => (i18n::tr_zh_str("定时回收"), pal.accent),
                _ => (i18n::tr_zh_str("内核护栏"), pal.text_muted),
            }
        };

        let layers = [
            ("core", i18n::tr_zh_str("层级 1 · 核心引擎与窗口壳层"), "cpu"),
            ("search_files", i18n::tr_zh_str("层级 2 · 全局搜索与文件增强"), "search"),
            ("capture_media", i18n::tr_zh_str("层级 3 · 截图、贴图、历史与录屏"), "camera"),
            ("ai_ocr", i18n::tr_zh_str("层级 4 · 离线 AI、OCR 与图像修复"), "scan-text"),
            ("productivity", i18n::tr_zh_str("层级 5 · 剪贴板、待办与动作流"), "layers"),
            ("input_overlay", i18n::tr_zh_str("层级 6 · 输入钩子、窗口管理与演示浮层"), "shield"),
        ];

        // 实时 3 列遥测数据
        let core_val = if host_ws > 0.0 {
            format!("{host_ws:.1} MB")
        } else {
            i18n::tr_zh_str("待联机采样")
        };
        let core_sub = fmt_bilingual(
            "CPU {{cpu}}%",
            "CPU {{cpu}}%",
            &[("cpu", &format!("{cpu_pct:.1}"))],
        );
        let gpui_sub = if is_warm_standby {
            i18n::t_or_str("", "极速热待命 · <35ms", "Warm Standby · <35ms")
        } else {
            fmt_bilingual(
                "自动归零 · {{time}}",
                "Auto-exit · {{time}}",
                &[("time", &format_duration_zh(eff_idle_exit_sec))],
            )
        };
        let (wm_val, wm_sub, wm_muted) = if !wm_enabled {
            (
                "0.0 MB".to_string(),
                i18n::t_or_str("", "已停用 · 零开销", "Disabled · 0 MB"),
                true,
            )
        } else if self.wm_running && self.wm_ram_mb > 0.0 {
            let sub = if self.wm_pid > 0 {
                fmt_bilingual(
                    "运行中 · PID {{pid}}",
                    "Running · PID {{pid}}",
                    &[("pid", &self.wm_pid.to_string())],
                )
            } else {
                i18n::tr_zh_str("独立轻代理运行")
            };
            (format!("{:.1} MB", self.wm_ram_mb), sub, false)
        } else if self.wm_running {
            (
                i18n::t_or_str("", "运行中", "Running"),
                i18n::tr_zh_str("独立轻代理运行"),
                false,
            )
        } else {
            (
                "0.0 MB".to_string(),
                i18n::t_or_str("", "按需待命", "On-demand standby"),
                true,
            )
        };

        let render_telemetry_col = |label: String, value: String, sub: String, val_color: Hsla, idx: usize| -> Div {
            v_flex()
                .flex_1()
                .min_w_0()
                .px(px(14.0))
                .py(px(10.0))
                .items_start_dir()
                .gap(px(2.5))
                .when(idx > 0 && !is_narrow, |d| d.border_start_1().border_color(pal.divider))
                .when(idx > 0 && is_narrow, |d| d.border_t_1().border_color(pal.divider))
                .child(
                    div()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(crate::typography::TYPE_TITLE))
                        .font_weight(FontWeight::BOLD)
                        .tabular_nums()
                        .text_color(val_color)
                        .text_start_dir()
                        .child(value),
                )
                .child(
                    div()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .child(sub),
                )
        };

        // 4 格关键自动回收阈值键值微条数据（完整展示双档，绝不截断）
        let threshold_items: [(String, String, String, bool); 4] = [
            (
                i18n::t_or_str("", "全窗归零", "Full Exit"),
                format_duration_zh(eff_idle_exit_sec),
                format!(
                    "SSD {} / HDD {}",
                    format_duration_zh(gpui_idle_exit_ssd_sec),
                    format_duration_zh(gpui_idle_exit_hdd_sec),
                ),
                !is_warm_standby,
            ),
            (
                i18n::t_or_str("", "浮窗销毁", "Popup SwapChain"),
                format_duration_zh(eff_popup_destroy_sec),
                format!(
                    "SSD {} / HDD {}",
                    format_duration_zh(gpui_popup_destroy_ssd_sec),
                    format_duration_zh(gpui_popup_destroy_hdd_sec),
                ),
                false,
            ),
            (
                i18n::t_or_str("", "搜索销毁", "Search Window"),
                format_duration_zh(eff_search_destroy_sec),
                format!(
                    "SSD {} / HDD {}",
                    format_duration_zh(gpui_search_destroy_ssd_sec),
                    format_duration_zh(gpui_search_destroy_hdd_sec),
                ),
                false,
            ),
            (
                i18n::t_or_str("", "QuickLook 销毁", "QuickLook"),
                format_duration_zh(eff_ql_destroy_sec),
                format!(
                    "SSD {} / HDD {}",
                    format_duration_zh(gpui_ql_destroy_ssd_sec),
                    format_duration_zh(gpui_ql_destroy_hdd_sec),
                ),
                false,
            ),
        ];

        let render_threshold_cell = |(title, active_val, detail, accented): (String, String, String, bool), show_start_div: bool| -> Div {
            v_flex()
                .flex_1()
                .min_w_0()
                .px(px(12.0))
                .py(px(8.5))
                .items_start_dir()
                .gap(px(2.0))
                .when(show_start_div, |d| d.border_start_1().border_color(pal.divider))
                .child(
                    div()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(crate::typography::TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(if accented { pal.accent_text } else { pal.text_primary })
                        .text_start_dir()
                        .child(active_val),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .child(detail),
                )
        };

        let render_radio_indicator = |selected: bool| -> Div {
            div()
                .size(px(17.0))
                .flex_shrink_0()
                .rounded(px(99.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(if selected { pal.accent } else { pal.surface_bg })
                .border_1()
                .border_color(if selected { pal.accent } else { pal.border_strong })
                .when(selected, |c| {
                    c.child(lucide_svg("check", 10.5).text_color(pal.on_accent))
                })
        };

        let matrix_open = self
            .ui_flags
            .get("perf_matrix_open")
            .copied()
            .unwrap_or(false);

        let mut root = v_flex()
            .gap(px(14.0))
            // ── 顶层 1：紧凑实时三列遥测 + 单行硬件自适应画像（1 张卡收束全量状态） ──
            .child(
                elevated_card(pal)
                    .child(
                        v_flex()
                            .px(px(16.0))
                            .pt(px(14.0))
                            .pb(px(14.0))
                            .gap(px(12.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(10.0))
                                    .child(
                                        h_dir()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(lucide_svg("memory-stick", 15.0).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or("", "实时运行占用", "Live Resource Footprint")),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                std_button("perf-refresh", i18n::tr_zh_str("重新采样"), BTN_H_COMPACT)
                                                    .outline()
                                                    .icon(t3k_btn_icon("refresh-cw"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.fetch_domain_for_page("performance", cx);
                                                        this.toast_text = Some((i18n::tr_zh_str("已刷新硬件画像与实时双进程内存遥测"), false));
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                std_button("perf-trim-now", i18n::tr_zh_str("立即释放闲置内存"), BTN_H_COMPACT)
                                                    .primary()
                                                    .icon(t3k_btn_icon("zap"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "perf.trimMemory",
                                                            json!({}),
                                                            i18n::tr_zh_str("已完成主引擎与闲置组件物理内存工作集修剪"),
                                                            "performance",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            // 3 列等宽精致指标区
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .overflow_hidden()
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row_dir())
                                    .child(render_telemetry_col(
                                        i18n::t_or_str("", "主引擎核心", "Core Engine"),
                                        core_val,
                                        core_sub,
                                        pal.accent_text,
                                        0,
                                    ))
                                    .child(render_telemetry_col(
                                        i18n::t_or_str("", "界面宿主 GPUI", "UI Host (GPUI)"),
                                        format!("{gpui_ws:.1} MB"),
                                        gpui_sub,
                                        pal.text_primary,
                                        1,
                                    ))
                                    .child(render_telemetry_col(
                                        i18n::t_or_str("", "窗口管理代理", "WindowKit Agent"),
                                        wm_val,
                                        wm_sub,
                                        if wm_muted { pal.text_secondary } else { pal.text_primary },
                                        2,
                                    )),
                            ),
                    )
                    // 单行极简 4 维硬件自适应画像条
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(16.0))
                            .py(px(9.5))
                            .border_t_1()
                            .border_color(pal.divider)
                            .flex_wrap()
                            .items_center()
                            .gap_x(px(16.0))
                            .gap_y(px(6.0))
                            .child(
                                h_dir()
                                    .gap(px(5.5))
                                    .items_center()
                                    .child(lucide_svg("memory-stick", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .tabular_nums()
                                            .text_color(pal.text_secondary)
                                            .child(mem_hw_label),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(5.5))
                                    .items_center()
                                    .child(lucide_svg("hard-drive", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(storage_hw_label),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(5.5))
                                    .items_center()
                                    .child(lucide_svg("monitor", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(os_hw_label),
                                    ),
                            )
                            .child({
                                let tip = gpu_hw_tip;
                                h_dir()
                                    .id("perf-hw-gpu-pill")
                                    .gap(px(5.5))
                                    .items_center()
                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                    .child(lucide_svg("cpu", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .tabular_nums()
                                            .text_color(pal.text_secondary)
                                            .child(gpu_hw_label),
                                    )
                            }),
                    ),
            )
            // ── 顶层 2：核心可操作区「界面空闲回收策略」+ 4 格关键阈值键值微条 ──
            .child(
                elevated_card(pal)
                    .child(
                        v_flex()
                            .p(px(16.0))
                            .gap(px(12.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(220.0))
                                            .items_start_dir()
                                            .gap(px(2.5))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .text_start_dir()
                                                    .child(i18n::t_or("", "界面空闲回收策略", "UI Idle Memory Policy")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .text_start_dir()
                                                    .child(tier_recommend_summary),
                                            ),
                                    )
                                    .child(status_pill(
                                        pal.accent,
                                        if recommend_warm_standby {
                                            i18n::tr_zh_str("本机档位默认：极速热待命")
                                        } else {
                                            i18n::tr_zh_str("本机档位默认：智能退场归零")
                                        },
                                        pal,
                                    )),
                            )
                            // 2 选 1 精致双模卡片（100% 跟随当前动态主题色，零硬编码色值）
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row_dir())
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .id("perf-gpui-policy-standby")
                                            .flex_1()
                                            .min_w_0()
                                            .p(px(12.0))
                                            .rounded(px(R_CONTROL))
                                            .items_start_dir()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if is_warm_standby {
                                                pal.accent_soft
                                            } else {
                                                pal.surface_elevated
                                            })
                                            .border_1()
                                            .border_color(if is_warm_standby {
                                                pal.accent
                                            } else {
                                                pal.border_hairline
                                            })
                                            .hover(move |s| {
                                                if is_warm_standby {
                                                    s.bg(pal.accent_soft).border_color(pal.accent)
                                                } else {
                                                    s.bg(pal.wash).border_color(pal.border_strong)
                                                }
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(obj) = this.domains.entry("general".into()).or_insert_with(|| json!({})).as_object_mut() {
                                                    obj.insert("gpuiMemoryPolicy".into(), json!("warm_standby"));
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "general.updateSettings",
                                                    json!({ "gpuiMemoryPolicy": "warm_standby" }),
                                                    i18n::tr_zh_str("已切换为「极速热待命」：关窗释放显存并保留空壳 15ms 级瞬弹"),
                                                    "performance",
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.0))
                                                    .child(
                                                        h_dir()
                                                            .min_w_0()
                                                            .gap(px(8.0))
                                                            .items_center()
                                                            .child(render_radio_indicator(is_warm_standby))
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(if is_warm_standby {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(i18n::t_or("", "极速热待命", "Warm Standby")),
                                                            )
                                                            .when(recommend_warm_standby, |r| {
                                                                r.child(
                                                                    div()
                                                                        .px(px(6.0))
                                                                        .py(px(1.5))
                                                                        .rounded(px(R_CHIP))
                                                                        .bg(pal.surface_bg)
                                                                        .border_1()
                                                                        .border_color(pal.accent_border)
                                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(pal.accent_text)
                                                                        .child(i18n::t_or("", "推荐", "Recommended")),
                                                                )
                                                            }),
                                                    )
                                                    .child(status_pill(
                                                        if is_warm_standby { pal.accent } else { pal.text_muted },
                                                        i18n::tr_zh_str("永久 15ms"),
                                                        pal,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .text_start_dir()
                                                    .child(i18n::tr_zh_str("关闭窗口后自动销毁空闲 SwapChain 帧缓冲并执行工作集软修剪，永久保留轻量化图形宿主换取右键托盘与 Alt+Space 随时毫秒级瞬弹")),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .id("perf-gpui-policy-auto")
                                            .flex_1()
                                            .min_w_0()
                                            .p(px(12.0))
                                            .rounded(px(R_CONTROL))
                                            .items_start_dir()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if !is_warm_standby {
                                                pal.accent_soft
                                            } else {
                                                pal.surface_elevated
                                            })
                                            .border_1()
                                            .border_color(if !is_warm_standby {
                                                pal.accent
                                            } else {
                                                pal.border_hairline
                                            })
                                            .hover(move |s| {
                                                if !is_warm_standby {
                                                    s.bg(pal.accent_soft).border_color(pal.accent)
                                                } else {
                                                    s.bg(pal.wash).border_color(pal.border_strong)
                                                }
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(obj) = this.domains.entry("general".into()).or_insert_with(|| json!({})).as_object_mut() {
                                                    obj.insert("gpuiMemoryPolicy".into(), json!("auto_exit"));
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "general.updateSettings",
                                                    json!({ "gpuiMemoryPolicy": "auto_exit" }),
                                                    i18n::tr_zh_str("已切换为「智能退场归零」：全部界面关闭后自动退场归 0 MB"),
                                                    "performance",
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.0))
                                                    .child(
                                                        h_dir()
                                                            .min_w_0()
                                                            .gap(px(8.0))
                                                            .items_center()
                                                            .child(render_radio_indicator(!is_warm_standby))
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(if !is_warm_standby {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(i18n::t_or("", "智能退场归零", "Smart Auto-Exit")),
                                                            )
                                                            .when(!recommend_warm_standby, |r| {
                                                                r.child(
                                                                    div()
                                                                        .px(px(6.0))
                                                                        .py(px(1.5))
                                                                        .rounded(px(R_CHIP))
                                                                        .bg(pal.surface_bg)
                                                                        .border_1()
                                                                        .border_color(pal.accent_border)
                                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(pal.accent_text)
                                                                        .child(i18n::t_or("", "推荐", "Recommended")),
                                                                )
                                                            }),
                                                    )
                                                    .child(status_pill(
                                                        if !is_warm_standby { pal.accent } else { pal.text_muted },
                                                        i18n::tr_zh_str("闲置 0 MB"),
                                                        pal,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .text_start_dir()
                                                    .child(i18n::tr_zh_fmt_str("自动适配硬件画像（SSD {{time}} / HDD {{time_2}}）：短时间内连续呼出保持 15ms 热复用，全部界面关闭并静置超期后优雅退出，连同显卡驱动堆一并归 0.0 MB", &[("time", &format!("{}", format_duration_zh(gpui_idle_exit_ssd_sec))), ("time_2", &format!("{}", format_duration_zh(gpui_idle_exit_hdd_sec)))])),
                                            ),
                                    ),
                            ),
                    )
                    // 紧贴底部的 4 格关键自动回收阈值键值微条（绝不截断双档文案）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .border_t_1()
                            .border_color(pal.divider)
                            .bg(pal.surface_elevated)
                            .child(
                                h_dir()
                                    .w_full()
                                    .px(px(14.0))
                                    .pt(px(8.0))
                                    .pb(px(4.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or("", "当前生效自动回收阈值", "Active Auto-Reclaim Thresholds")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(if use_hdd_tier {
                                                i18n::t_or("", "当前按 HDD 防抖档生效", "Active: HDD Guard Tier")
                                            } else {
                                                i18n::t_or("", "当前按 SSD 敏捷档生效", "Active: SSD Agile Tier")
                                            }),
                                    ),
                            )
                            .child({
                                let [t0, t1, t2, t3] = threshold_items;
                                if is_narrow {
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .child(render_threshold_cell(t0, false))
                                                .child(render_threshold_cell(t1, true)),
                                        )
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .border_t_1()
                                                .border_color(pal.divider)
                                                .child(render_threshold_cell(t2, false))
                                                .child(render_threshold_cell(t3, true)),
                                        )
                                        .into_any_element()
                                } else {
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .child(render_threshold_cell(t0, false))
                                        .child(render_threshold_cell(t1, true))
                                        .child(render_threshold_cell(t2, true))
                                        .child(render_threshold_cell(t3, true))
                                        .into_any_element()
                                }
                            }),
                    ),
            )
            // ── 顶层 3：「全链路自动内存治理策略（22 项）」默认优雅折叠披露栏 ──
            .child(
                elevated_card(pal).child(
                    h_dir()
                        .id("perf-matrix-toggle")
                        .w_full()
                        .min_w_0()
                        .min_h(px(48.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .gap(px(12.0))
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(move |s| s.bg(pal.wash))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let cur = this.ui_flags.get("perf_matrix_open").copied().unwrap_or(false);
                            this.ui_flags.insert("perf_matrix_open".into(), !cur);
                            cx.notify();
                        }))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(10.0))
                                .items_center()
                                .child(
                                    div()
                                        .size(px(28.0))
                                        .flex_shrink_0()
                                        .rounded(px(7.0))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(lucide_svg("layers", 14.0).text_color(pal.text_secondary)),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start_dir()
                                        .gap(px(2.0))
                                        .child(
                                            h_dir()
                                                .gap(px(8.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::t_or("", "全链路自动内存治理策略", "Full-Stack Memory Governance Policies")),
                                                )
                                                .child(
                                                    div()
                                                        .px(px(7.0))
                                                        .py(px(1.5))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.control_track)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .tabular_nums()
                                                        .whitespace_nowrap()
                                                        .text_color(pal.text_secondary)
                                                        .child(fmt_bilingual(
                                                            "{{count}} 项 · 6 大层级",
                                                            "{{count}} items · 6 layers",
                                                            &[("count", &policies.len().to_string())],
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .truncate()
                                                .text_start_dir()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "按需冷启、峰值预算封顶与冷路径自动回收明细，支持按机制筛选并直达设置",
                                                    "On-demand cold start, peak caps & idle reclaim details with direct setting links",
                                                )),
                                        ),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(4.5))
                                .items_center()
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .whitespace_nowrap()
                                        .text_color(pal.text_secondary)
                                        .child(if matrix_open {
                                            i18n::t_or("", "收起详情", "Collapse")
                                        } else {
                                            i18n::t_or("", "展开详情", "Expand")
                                        }),
                                )
                                .child(
                                    lucide_svg(
                                        if matrix_open { "chevron-up" } else { "chevron-down" },
                                        14.0,
                                    )
                                    .text_color(pal.text_muted),
                                ),
                        ),
                ),
            );

        if !matrix_open {
            return root;
        }

        // 展开后的 6 态机制筛选芯片条
        root = root.child(
            h_dir()
                .w_full()
                .min_w_0()
                .gap(px(5.0))
                .flex_wrap()
                .items_center()
                .children(mech_pills.into_iter().map(|(mid, lbl)| {
                    let cnt = count_mech(mid);
                    let active = mech_filter == mid;
                    let next_m = mid.to_string();
                    selectable_chip(
                        SharedString::from(format!("perf-mech-{mid}")),
                        format!("{lbl} ({cnt})"),
                        active,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ui_strings.insert("perf_mech_filter".into(), next_m.clone());
                        cx.notify();
                    }))
                })),
        );

        // 6 大架构层级完整 22 项策略清单（右对齐统一指标胶囊 + 带细边框跳转小胶囊）
        for (layer_id, layer_title, layer_icon) in layers {
            let matched: Vec<&PerfPolicyItem> = policies
                .iter()
                .filter(|p| p.layer == layer_id)
                .filter(|p| mech_filter == "all" || p.mech == mech_filter)
                .collect();
            if matched.is_empty() {
                continue;
            }
            root = root.child(
                elevated_card(pal)
                    .overflow_hidden()
                    .child(
                        h_dir()
                            .px(px(16.0))
                            .py(px(9.5))
                            .bg(pal.surface_elevated)
                            .border_b_1()
                            .border_color(pal.divider)
                            .items_center()
                            .justify_between()
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg(layer_icon, 14.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(layer_title),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .tabular_nums()
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt_str("{{count}} 项策略", &[("count", &format!("{}", matched.len()))])),
                            ),
                    )
                    .children(matched.into_iter().enumerate().map(|(idx, item)| {
                        let (m_lbl, m_col) = mech_meta(item.mech);
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(16.0))
                            .py(px(11.0))
                            .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(240.0))
                                    .items_start_dir()
                                    .gap(px(3.0))
                                    .child(
                                        h_dir()
                                            .min_w_0()
                                            .gap(px(7.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(truncated_text_with_tooltip(
                                                SharedString::from(format!("perf-pol-title-{layer_id}-{idx}")),
                                                item.title.clone(),
                                                crate::typography::TYPE_BODY,
                                                FontWeight::SEMIBOLD,
                                                pal.text_primary,
                                            ))
                                            .child(status_pill(m_col, m_lbl, pal)),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            SharedString::from(format!("perf-pol-desc-{layer_id}-{idx}")),
                                            item.desc.clone(),
                                            crate::typography::TYPE_CAPTION,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .h(px(24.0))
                                            .px(px(8.0))
                                            .flex()
                                            .items_center()
                                            .rounded(px(R_CHIP))
                                            .bg(pal.control_track)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .font_family(cached_mono_font_family())
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .tabular_nums()
                                            .whitespace_nowrap()
                                            .text_color(pal.text_secondary)
                                            .child(item.param_badge.clone()),
                                    )
                                    .when_some(item.nav_target.clone(), |r, (target_page, sub_tab, btn_lbl)| {
                                        r.child(
                                            h_dir()
                                                .id(SharedString::from(format!("perf-nav-{layer_id}-{idx}")))
                                                .flex_shrink_0()
                                                .h(px(24.0))
                                                .px(px(8.0))
                                                .gap(px(3.5))
                                                .items_center()
                                                .rounded(px(R_CHIP))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .cursor_pointer()
                                                .text_color(pal.text_secondary)
                                                .hover(move |s| {
                                                    s.bg(pal.wash)
                                                        .border_color(pal.border_strong)
                                                        .text_color(pal.accent_text)
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let tab_opt = (!sub_tab.is_empty()).then(|| sub_tab.to_string());
                                                    this.navigate(target_page, tab_opt, cx);
                                                }))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .whitespace_nowrap()
                                                        .child(btn_lbl),
                                                )
                                                .child(
                                                    lucide_svg(icon_chevron_forward(), 12.0)
                                                        .text_color(pal.text_muted),
                                                ),
                                        )
                                    }),
                            )
                    })),
            );
        }

        root
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 7. 关于与开源信息工作台 (about) — 一体化极简品牌更新主卡 + Inset Grouped 清单 + 折叠技术栈
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_about_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let app_ver = self
            .system_info
            .get("appVersion")
            .or_else(|| self.system_info.get("version"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(env!("CARGO_PKG_VERSION"))
            .to_string();
        let build_date = self
            .system_info
            .get("buildDate")
            .and_then(Value::as_str)
            .unwrap_or("2026")
            .to_string();
        let is_portable = self
            .update_state
            .get("isPortable")
            .and_then(Value::as_bool)
            .or_else(|| self.system_info.get("isPortable").and_then(Value::as_bool))
            .unwrap_or(false);

        // 严格对齐 UpdateChecker.cpp 更新通道状态机，100% 消灭裸英文枚举
        let upd_status_raw = self
            .update_state
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("idle");
        let has_update = self
            .update_state
            .get("hasUpdate")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ready_flag = self
            .update_state
            .get("readyToInstall")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let latest_ver = self
            .update_state
            .get("latestVersion")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let latest_ver_clean = latest_ver.trim_start_matches(['v', 'V']).to_string();
        let release_url = self
            .update_state
            .get("releaseUrl")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("https://github.com/yuan278501381/tools3000/releases")
            .to_string();
        let asset_size = self.update_state.get("assetSize").and_then(Value::as_u64).unwrap_or(0);
        let downloaded_bytes = self
            .update_state
            .get("downloadedBytes")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let progress_pct = self
            .update_state
            .get("progress")
            .and_then(Value::as_f64)
            .map(|p| if p <= 1.0 && p > 0.0 { p * 100.0 } else { p })
            .or_else(|| {
                if asset_size > 0 {
                    Some((downloaded_bytes as f64 / asset_size as f64) * 100.0)
                } else {
                    None
                }
            })
            .unwrap_or(0.0)
            .clamp(0.0, 100.0);
        let upd_error_raw = self
            .update_state
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();

        let dismissed_flag = self
            .update_state
            .get("dismissed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dismissed_ver = self
            .update_state
            .get("dismissedVersion")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_start_matches(['v', 'V']).to_string())
            .unwrap_or_else(|| latest_ver_clean.clone());

        let is_ready = upd_status_raw.eq_ignore_ascii_case("readyToInstall") || ready_flag;
        let is_downloading = upd_status_raw.eq_ignore_ascii_case("downloading");
        let is_checking = upd_status_raw.eq_ignore_ascii_case("checking");
        let is_error = upd_status_raw.eq_ignore_ascii_case("error") || !upd_error_raw.is_empty();
        let is_dismissed = (upd_status_raw.eq_ignore_ascii_case("dismissed") || dismissed_flag)
            && !is_ready
            && !is_downloading
            && !is_checking;
        let is_available = (upd_status_raw.eq_ignore_ascii_case("available") || has_update)
            && !is_ready
            && !is_downloading
            && !is_dismissed;
        let is_up_to_date = upd_status_raw.eq_ignore_ascii_case("upToDate") && !is_dismissed;
        let is_unavailable = upd_status_raw.eq_ignore_ascii_case("unavailable");

        let upd_error_zh = match upd_error_raw {
            "checksumMismatch" => i18n::tr_zh_str("安装包 SHA-256 完整性校验未通过，出于安全已自动丢弃临时文件，请点击重试下载或前往 GitHub 手动获取。"),
            "downloadFailed" => i18n::tr_zh_str("安装包下载中断或网络超时，请检查网络连接后点击「重试下载」。"),
            "rateLimited" => i18n::tr_zh_str("GitHub 发布接口短时间请求频率受限，请稍候片刻再检查更新。"),
            other if !other.is_empty() => i18n::tr_zh_fmt_str("更新过程发生异常：{{other}}", &[("other", &format!("{}", other))]),
            _ => String::new(),
        };

        let show_upd_strip = is_ready
            || is_downloading
            || is_checking
            || is_error
            || is_dismissed
            || is_available
            || is_up_to_date
            || is_unavailable;

        let edition_label = if is_portable {
            i18n::tr_zh_str("便携版")
        } else {
            i18n::tr_zh_str("标准安装版")
        };
        let meta_subtitle = fmt_bilingual(
            "v{{ver}} · {{edition}} · 构建 {{date}}",
            "v{{ver}} · {{edition}} · Build {{date}}",
            &[
                ("ver", &app_ver),
                ("edition", &edition_label),
                ("date", &build_date),
            ],
        );

        let stack_open = self.ui_flags.get("about_stack_open").copied().unwrap_or(false);
        let rel_url_top = release_url.clone();
        let rel_url_strip = release_url.clone();

        // 主卡右侧垂直居中智能主动作按钮（完整承接更新状态机）
        let primary_update_cta = if is_ready {
            std_button(
                "about-install-upd",
                i18n::t_or("", "立即重启安装", "Restart & Install"),
                BTN_H_STANDARD,
            )
            .primary()
            .icon(t3k_btn_icon("power"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.invoke_host_action(
                    "app.installUpdate",
                    json!({}),
                    i18n::tr_zh_str("正在启动已校验的安装包并重启 Tools3000..."),
                    cx,
                );
            }))
        } else if is_downloading {
            std_button(
                "about-dl-progress",
                fmt_bilingual(
                    "正在下载 {{pct}}%",
                    "Downloading {{pct}}%",
                    &[("pct", &format!("{progress_pct:.0}"))],
                ),
                BTN_H_STANDARD,
            )
            .primary()
            .disabled(true)
            .loading(true)
            .loading_icon(t3k_btn_icon("loader-circle"))
        } else if is_checking {
            std_button("about-check-upd", i18n::tr_zh_str("正在检查..."), BTN_H_STANDARD)
                .outline()
                .disabled(true)
                .loading(true)
                .loading_icon(t3k_btn_icon("loader-circle"))
        } else if is_available {
            std_button(
                "about-dl-upd",
                if is_portable {
                    i18n::tr_zh_str("下载便携包")
                } else {
                    i18n::t_or_str("", "立即更新", "Update Now")
                },
                BTN_H_STANDARD,
            )
            .primary()
            .icon(t3k_btn_icon("download"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.invoke_host_action_and_refresh(
                    "app.downloadUpdate",
                    json!({}),
                    i18n::tr_zh_str("已开始后台下载并校验新版本安装包"),
                    "about",
                    cx,
                );
            }))
        } else if is_error && (has_update || !latest_ver_clean.is_empty()) {
            std_button("about-dl-upd", i18n::tr_zh_str("重试下载"), BTN_H_STANDARD)
                .primary()
                .icon(t3k_btn_icon("download"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.invoke_host_action_and_refresh(
                        "app.downloadUpdate",
                        json!({}),
                        i18n::tr_zh_str("已开始后台下载并校验新版本安装包"),
                        "about",
                        cx,
                    );
                }))
        } else if is_unavailable {
            std_button(
                "about-open-rel-top",
                i18n::t_or("", "打开下载页", "Open Downloads"),
                BTN_H_STANDARD,
            )
            .outline()
            .icon(t3k_btn_icon("external-link"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.invoke_host_action(
                    "system.openUrl",
                    json!({ "url": rel_url_top }),
                    i18n::tr_zh_str("已在浏览器打开 GitHub Release 发布页"),
                    cx,
                );
            }))
        } else {
            std_button("about-check-upd", i18n::tr_zh_str("检查更新"), BTN_H_STANDARD)
                .outline()
                .icon(t3k_btn_icon("refresh-cw"))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(obj) = this.update_state.as_object_mut() {
                        obj.insert("dismissed".into(), json!(false));
                        obj.insert("status".into(), json!("checking"));
                        obj.remove("error");
                    } else {
                        this.update_state = json!({ "status": "checking", "dismissed": false });
                    }
                    this.invoke_host_action_and_refresh(
                        "app.checkForUpdates",
                        json!({}),
                        i18n::tr_zh_str("已向发布通道发起最新版本检查"),
                        "about",
                        cx,
                    );
                    cx.notify();
                }))
        };

        v_flex()
            .gap(px(14.0))
            // ── 1. 一体化极简品牌与更新主卡 ──
            .child(
                elevated_card(pal)
                    // 上半区：48×48 官方图标 + 品牌标题与精炼副标 + 右侧垂直居中主动作按钮
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(18.0))
                            .py(px(16.0))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(14.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w(px(220.0))
                                    .gap(px(14.0))
                                    .items_center()
                                    .child(tools3000_brand_logo_framed(pal, 48.0, 32.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(2.5))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_DISPLAY))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(pal.text_primary)
                                                    .text_start_dir()
                                                    .child("Tools3000"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .tabular_nums()
                                                    .text_color(pal.text_secondary)
                                                    .text_start_dir()
                                                    .child(meta_subtitle),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .text_start_dir()
                                                    .child(i18n::t_or(
                                                        "",
                                                        "面向 Windows 效率用户的零侵入原生桌面效率套件",
                                                        "Zero-intrusion native desktop productivity suite for Windows",
                                                    )),
                                            ),
                                    ),
                            )
                            .child(h_dir().flex_shrink_0().items_center().child(primary_update_cta)),
                    )
                    // 中段：内联更新状态微条（仅在非空闲态呈现，完整承载下载进度、发现新版、失败重试、忽略恢复与已是最新）
                    .when(show_upd_strip, |card| {
                        let strip_bg = if is_error {
                            hex_alpha(0xEF4444, if pal.dark { 0x1A } else { 0x0C })
                        } else {
                            pal.surface_elevated
                        };
                        let open_rel_url = rel_url_strip.clone();
                        card.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .px(px(18.0))
                                .py(px(10.0))
                                .bg(strip_bg)
                                .border_t_1()
                                .border_color(pal.divider)
                                .gap(px(7.0))
                                .when(is_downloading, |col| {
                                    let dl_mb = downloaded_bytes as f64 / (1024.0 * 1024.0);
                                    let tot_mb = asset_size as f64 / (1024.0 * 1024.0);
                                    let ratio = (progress_pct / 100.0).clamp(0.02, 1.0) as f32;
                                    col.child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(10.0))
                                            .child(
                                                h_dir()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .child(lucide_svg("download", 14.0).text_color(pal.accent_text))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .tabular_nums()
                                                            .text_color(pal.text_secondary)
                                                            .text_start_dir()
                                                            .child(if asset_size > 0 {
                                                                i18n::tr_zh_fmt_str("正在后台下载并校验 SHA-256：{{dl_mb}} MB / {{tot_mb}} MB", &[("dl_mb", &format!("{:.1}", dl_mb)), ("tot_mb", &format!("{:.1}", tot_mb))])
                                                            } else {
                                                                i18n::tr_zh_str("正在从发布节点拉取新版本安装包...")
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .tabular_nums()
                                                    .text_color(pal.accent_text)
                                                    .child(format!("{progress_pct:.0}%")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(5.0))
                                            .rounded(px(99.0))
                                            .bg(pal.control_track)
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .w(gpui_kit::relative(ratio))
                                                    .h_full()
                                                    .rounded(px(99.0))
                                                    .bg(pal.accent),
                                            ),
                                    )
                                })
                                .when(!is_downloading, |col| {
                                    let (ic_name, ic_col, msg_col, msg_text) = if is_error {
                                        let err = if upd_error_zh.is_empty() {
                                            i18n::t_or_str(
                                                "",
                                                "更新检查或下载失败，请检查网络连接后重试。",
                                                "Update check or download failed. Check network and retry.",
                                            )
                                        } else {
                                            upd_error_zh.clone()
                                        };
                                        ("circle-alert", pal.danger, pal.danger, err)
                                    } else if is_ready {
                                        (
                                            "check-circle-2",
                                            pal.success,
                                            pal.text_secondary,
                                            i18n::tr_zh_fmt_str("新版本 v{{latest_ver}} 已下载并通过 SHA-256 哈希验真，点击「立即安装并重启」无缝就地升级。", &[("latest_ver", &latest_ver_clean)]),
                                        )
                                    } else if is_dismissed {
                                        let txt = if dismissed_ver.is_empty() {
                                            i18n::tr_zh_str("已忽略当前新版本更新提醒")
                                        } else {
                                            i18n::tr_zh_fmt_str("已忽略版本 v{{dismissed_ver}} 更新提醒", &[("dismissed_ver", &dismissed_ver)])
                                        };
                                        ("bell", pal.warning, pal.text_secondary, txt)
                                    } else if is_available {
                                        (
                                            "sparkles",
                                            pal.accent_text,
                                            pal.text_secondary,
                                            i18n::tr_zh_fmt_str("检测到官方新版本 v{{latest_ver}}，安装包支持自动校验与零数据丢失就地升级。", &[("latest_ver", &latest_ver_clean)]),
                                        )
                                    } else if is_checking {
                                        (
                                            "loader-circle",
                                            pal.accent_text,
                                            pal.text_muted,
                                            i18n::tr_zh_str("正在连接 GitHub Releases 核对最新发行版本..."),
                                        )
                                    } else if is_up_to_date {
                                        (
                                            "check-circle-2",
                                            pal.success,
                                            pal.text_secondary,
                                            i18n::tr_zh_fmt_str("当前运行的 v{{app_ver}} 已是最新正式版本。", &[("app_ver", &app_ver)]),
                                        )
                                    } else {
                                        (
                                            "info",
                                            pal.text_muted,
                                            pal.text_muted,
                                            i18n::tr_zh_str("当前构建或离线环境未启用自动更新，可随时前往 GitHub Releases 获取最新版。"),
                                        )
                                    };

                                    col.child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                h_dir()
                                                    .flex_1()
                                                    .min_w(px(200.0))
                                                    .gap(px(7.5))
                                                    .items_center()
                                                    .child(lucide_svg(ic_name, 14.0).text_color(ic_col))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .whitespace_normal()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .tabular_nums()
                                                            .text_color(msg_col)
                                                            .text_start_dir()
                                                            .child(msg_text),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .when(is_dismissed, |r| {
                                                        r.child(
                                                            std_button(
                                                                "about-restore-upd",
                                                                i18n::t_or("", "恢复提醒", "Restore Reminder"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .icon(t3k_btn_icon("refresh-cw"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if let Some(obj) = this.update_state.as_object_mut() {
                                                                    obj.insert("dismissed".into(), json!(false));
                                                                    obj.insert("status".into(), json!("checking"));
                                                                    obj.remove("error");
                                                                } else {
                                                                    this.update_state = json!({
                                                                        "status": "checking",
                                                                        "dismissed": false
                                                                    });
                                                                }
                                                                this.invoke_host_action_and_refresh(
                                                                    "app.checkForUpdates",
                                                                    json!({}),
                                                                    i18n::tr_zh_str("已恢复更新提醒并正在重新检查最新版本"),
                                                                    "about",
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                            })),
                                                        )
                                                        .when(has_update, |r2| {
                                                            r2.child(
                                                                std_button(
                                                                    "about-dl-dismissed",
                                                                    if is_portable { i18n::tr_zh_str("下载便携包") } else { i18n::tr_zh_str("直接下载") },
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .ghost()
                                                                .icon(t3k_btn_icon("download"))
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.invoke_host_action_and_refresh(
                                                                        "app.downloadUpdate",
                                                                        json!({}),
                                                                        i18n::tr_zh_str("已恢复并开始后台下载新版本安装包"),
                                                                        "about",
                                                                        cx,
                                                                    );
                                                                })),
                                                            )
                                                        })
                                                    })
                                                    .when(is_available, |r| {
                                                        r.child(
                                                            std_button("about-dismiss-upd", i18n::tr_zh_str("忽略此版本"), BTN_H_COMPACT)
                                                                .ghost()
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.invoke_host_action_and_refresh(
                                                                        "app.dismissUpdate",
                                                                        json!({}),
                                                                        i18n::tr_zh_str("已暂时忽略此版本更新提醒"),
                                                                        "about",
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                    })
                                                    .when(is_error && !has_update && latest_ver_clean.is_empty(), |r| {
                                                        r.child(
                                                            std_button("about-retry-dl-err", i18n::tr_zh_str("重试下载"), BTN_H_COMPACT)
                                                                .outline()
                                                                .icon(t3k_btn_icon("download"))
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.invoke_host_action_and_refresh(
                                                                        "app.downloadUpdate",
                                                                        json!({}),
                                                                        i18n::tr_zh_str("已开始后台下载并校验新版本安装包"),
                                                                        "about",
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                    })
                                                    .when(is_ready || is_available || is_dismissed || is_error || is_unavailable, |r| {
                                                        let u = open_rel_url.clone();
                                                        r.child(
                                                            std_button("about-open-rel", i18n::tr_zh_str("打开发布页"), BTN_H_COMPACT)
                                                                .ghost()
                                                                .icon(t3k_btn_icon("external-link"))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.invoke_host_action(
                                                                        "system.openUrl",
                                                                        json!({ "url": u }),
                                                                        i18n::tr_zh_str("已在浏览器打开 GitHub Release 发布页"),
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                    }),
                                            ),
                                    )
                                }),
                        )
                    })
                    // 底栏轻操作条：4 枚清爽幽灵按钮 + 右侧低调极简双架构胶囊
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(14.0))
                            .py(px(9.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        std_button("about-whats-new", i18n::tr_zh_str("查看更新日志"), BTN_H_COMPACT)
                                            .ghost()
                                            .icon(t3k_btn_icon("sparkles"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.active_modal = Some(ActiveModal::WhatsNew);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        std_button("about-feedback", i18n::tr_zh_str("提交问题反馈"), BTN_H_COMPACT)
                                            .ghost()
                                            .icon(t3k_btn_icon("message-square-plus"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.active_modal = Some(ActiveModal::Feedback);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        std_button(
                                            "about-lnk-repo",
                                            i18n::t_or("", "GitHub 仓库", "GitHub Repo"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .icon(t3k_btn_icon("globe"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "system.openUrl",
                                                json!({ "url": "https://github.com/yuan278501381/tools3000" }),
                                                i18n::tr_zh_fmt_str("已在浏览器打开：{{lbl}}", &[("lbl", &i18n::tr_zh_str("GitHub 开源仓库"))]),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "about-lnk-license",
                                            i18n::t_or("", "GPL-3.0 协议", "GPL-3.0 License"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .icon(t3k_btn_icon("shield"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "system.openUrl",
                                                json!({ "url": "https://github.com/yuan278501381/tools3000/blob/main/LICENSE" }),
                                                i18n::tr_zh_str("已在浏览器打开 GPL-3.0 开源协议"),
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(2.5))
                                    .flex_shrink_0()
                                    .rounded(px(R_CHIP))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .whitespace_nowrap()
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate("Windows x64 / ARM64")),
                            ),
                    ),
            )
            // ── 2. 极简 Apple Settings 风格 Inset Grouped 导航清单卡 + 原位折叠技术栈网格 ──
            .child(
                elevated_card(pal)
                    .child(
                        inset_nav_row(
                            "about-nav-compare",
                            "gauge",
                            i18n::tr_zh_str("功能边界与实机内存对比"),
                            i18n::t_or(
                                "",
                                "客观对比同类工具定位与真实实机内存基准",
                                "Objective positioning & real-machine memory benchmarks",
                            ),
                            None,
                            false,
                            true,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.invoke_host_action(
                                "system.openUrl",
                                json!({ "url": "https://tools3000.org/compare.html" }),
                                i18n::tr_zh_str("已在浏览器打开功能边界与实机对比页"),
                                cx,
                            );
                        })),
                    )
                    .child(
                        inset_nav_row(
                            "about-nav-stats",
                            "chart-column",
                            i18n::tr_zh_str("公开实时统计与零隐私声明"),
                            i18n::t_or(
                                "",
                                "所有匿名聚合分布完全公开，零设备 ID 可审计",
                                "Public aggregate stats with zero device IDs, fully auditable",
                            ),
                            None,
                            true,
                            true,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.invoke_host_action(
                                "system.openUrl",
                                json!({ "url": "https://tools3000.org/stats.html" }),
                                i18n::tr_zh_str("已在浏览器打开公开实时统计与零隐私声明页"),
                                cx,
                            );
                        })),
                    )
                    .child(
                        inset_nav_row(
                            "about-nav-perf",
                            "memory-stick",
                            i18n::t_or("", "内存治理与性能策略", "Memory Governance & Performance"),
                            i18n::t_or(
                                "",
                                "查看实时工作集占用与跨硬件自动回收阈值",
                                "Inspect live working set & hardware-adaptive reclaim thresholds",
                            ),
                            None,
                            true,
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate("performance", None, cx);
                        })),
                    )
                    .child(
                        inset_nav_row(
                            "about-toggle-stack",
                            "layers",
                            i18n::t_or("", "技术栈与开源组件", "Tech Stack & Open Source"),
                            i18n::t_or(
                                "",
                                "C++20 · Rust · GPUI 0.3 · ONNX Runtime 等核心架构",
                                "C++20 · Rust · GPUI 0.3 · ONNX Runtime & core architecture",
                            ),
                            Some(if stack_open {
                                i18n::t_or("", "收起 · 16 项", "Collapse · 16")
                            } else {
                                i18n::t_or("", "16 项", "16 items")
                            }),
                            true,
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let cur = this.ui_flags.get("about_stack_open").copied().unwrap_or(false);
                            this.ui_flags.insert("about_stack_open".into(), !cur);
                            cx.notify();
                        })),
                    )
                    // 3. 技术栈与开源组件矩阵（默认折叠，展开为 4 梯队 2 列工整结构化网格）
                    .when(stack_open, |card| {
                        let tiers: Vec<(String, Vec<(String, String)>)> = vec![
                            (
                                i18n::tr_zh_str("一、原生系统与图形底座"),
                                vec![
                                    ("C++20".to_string(), i18n::tr_zh_str("核心微内核与零开销钩子")),
                                    ("Win32 / DWM".to_string(), i18n::tr_zh_str("无边框原生窗口与硬件圆角")),
                                    ("Direct2D / DirectWrite".to_string(), i18n::tr_zh_str("高分屏矢量画布与贴图渲染")),
                                    ("Windows Graphics Capture".to_string(), i18n::tr_zh_str("低延迟演播室录屏采集")),
                                ],
                            ),
                            (
                                i18n::tr_zh_str("二、现代原生界面与存储"),
                                vec![
                                    ("Rust".to_string(), i18n::tr_zh_str("内存安全原生宿主与扩展工具")),
                                    ("GPUI 0.3.0".to_string(), i18n::tr_zh_str("GPU 加速原生设置中心、极速搜索与悬浮层")),
                                    (i18n::tr_zh_str("GPUI 0.3 + 纯 Rust 原生待办引擎"), i18n::tr_zh_str("独立任务栏固定 To Do 与本地持久化待办引擎")),
                                    ("SQLite WAL".to_string(), i18n::tr_zh_str("高并发剪贴板与截图历史存储")),
                                ],
                            ),
                            (
                                i18n::tr_zh_str("三、离线 AI 与视觉引擎"),
                                vec![
                                    ("PP-OCRv6".to_string(), i18n::tr_zh_str("高精度离线多语种文字识别")),
                                    ("ONNX Runtime".to_string(), i18n::tr_zh_str("跨硬件本地模型推理引擎")),
                                    ("DirectML".to_string(), i18n::tr_zh_str("Windows 通用 GPU 硬件推理加速")),
                                    ("MI-GAN".to_string(), i18n::tr_zh_str("离线高质量图像智能消除修复")),
                                ],
                            ),
                            (
                                i18n::tr_zh_str("四、构建分发与安全签名"),
                                vec![
                                    ("CMake / Cargo".to_string(), i18n::tr_zh_str("x64 与 ARM64 双架构统一构建")),
                                    ("Inno Setup".to_string(), i18n::tr_zh_str("零系统污染轻量安装包引擎")),
                                    ("Lucide Icons".to_string(), i18n::tr_zh_str("100% 矢量化 24px 视觉体系")),
                                    ("SignPath Foundation".to_string(), i18n::tr_zh_str("开源项目免费可信代码签名")),
                                ],
                            ),
                        ];
                        card.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .px(px(16.0))
                                .py(px(14.0))
                                .border_t_1()
                                .border_color(pal.divider)
                                .gap(px(12.0))
                                .children(tiers.into_iter().map(|(tier_name, items)| {
                                    let rows: Vec<Vec<(String, String)>> =
                                        items.chunks(2).map(|c| c.to_vec()).collect();
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .items_start_dir()
                                        .child(
                                            div()
                                                .text_start_dir()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child(tier_name),
                                        )
                                        .children(rows.into_iter().map(|pair| {
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row_dir())
                                                .gap(px(8.0))
                                                .children(pair.into_iter().map(|(name, role)| {
                                                    let is_ascii = name.is_ascii();
                                                    let title_el = if is_ascii {
                                                        ltr_isolate(&name)
                                                    } else {
                                                        SharedString::from(name)
                                                    };
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .px(px(12.0))
                                                        .py(px(9.0))
                                                        .rounded(px(R_CONTROL))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .items_start_dir()
                                                        .gap(px(2.5))
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .text_start_dir()
                                                                .when(is_ascii, |d| {
                                                                    d.font_family(cached_mono_font_family())
                                                                })
                                                                .text_size(px(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(title_el),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .text_start_dir()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(role),
                                                        )
                                                }))
                                        }))
                                })),
                        )
                    }),
            )
            // ── 4. 底部终章微光落款「世事纷繁，托盘清净。」与居中本地化版权/签名致谢页脚 ──
            .child(
                v_flex()
                    .w_full()
                    .mt(px(16.0))
                    .pb(px(10.0))
                    .gap(px(14.0))
                    .items_center()
                    .child(closing_motto_banner(i18n::tr_zh_str("世事纷繁，托盘清净。"), pal))
                    .child(
                        v_flex()
                            .w_full()
                            .pt(px(14.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .gap(px(5.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_center()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .text_size(px(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(ltr_isolate("Copyright © 2026"))
                                    .child(
                                        div()
                                            .id("about-footer-author")
                                            .cursor_pointer()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .hover(move |s| s.text_color(pal.accent_text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.openUrl",
                                                    json!({ "url": "https://github.com/yuan278501381" }),
                                                    i18n::tr_zh_str("已在浏览器打开作者 GitHub 主页"),
                                                    cx,
                                                );
                                            }))
                                            .child(ltr_isolate("Yy1 (GitHub yuan278501381)")),
                                    )
                                    .child(i18n::t_or(
                                        "",
                                        "及 Tools3000 贡献者。",
                                        "& Tools3000 Contributors.",
                                    )),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_center()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("", "基于", "Licensed under the"))
                                    .child(
                                        div()
                                            .id("about-footer-license")
                                            .cursor_pointer()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .hover(move |s| s.text_color(pal.accent_text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.openUrl",
                                                    json!({ "url": "https://github.com/yuan278501381/Tools3000/blob/main/LICENSE" }),
                                                    i18n::tr_zh_str("已在浏览器打开 GPL-3.0 开源协议"),
                                                    cx,
                                                );
                                            }))
                                            .child(ltr_isolate("GPL-3.0")),
                                    )
                                    .child(i18n::t_or(
                                        "",
                                        "开源协议发布 · 为极致效率匠心打造。",
                                        "License. Designed with passion for extreme productivity.",
                                    )),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_center()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("", "免费代码签名由", "Free code signing provided by"))
                                    .child(
                                        div()
                                            .id("about-signpath-io")
                                            .cursor_pointer()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .hover(move |s| s.text_color(pal.accent_text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.openUrl",
                                                    json!({ "url": "https://signpath.io/" }),
                                                    i18n::tr_zh_str("已在浏览器打开 SignPath.io"),
                                                    cx,
                                                );
                                            }))
                                            .child(ltr_isolate("SignPath.io")),
                                    )
                                    .child(i18n::t_or("", "提供，证书由", ", certificate by"))
                                    .child(
                                        div()
                                            .id("about-signpath-org")
                                            .cursor_pointer()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .hover(move |s| s.text_color(pal.accent_text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.openUrl",
                                                    json!({ "url": "https://signpath.org/" }),
                                                    i18n::tr_zh_str("已在浏览器打开 SignPath Foundation"),
                                                    cx,
                                                );
                                            }))
                                            .child(ltr_isolate("SignPath Foundation")),
                                    )
                                    .child(i18n::t_or("", "签发。", ".")),
                            ),
                    ),
            )
    }
}
