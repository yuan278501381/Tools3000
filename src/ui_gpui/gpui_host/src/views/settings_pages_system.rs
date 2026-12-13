// ─────────────────────────────────────────────────────────────────────────────
// settings_pages_system.rs — 7 大系统与洞察专属工作台
//
// 覆盖页面：
//   1. general     — 主题/强调色、默认文件管理器、渲染引擎热切、三通道云备份、全局排除应用；
//   2. plugins     — 4 大业务域 15 内置模块总控、状态筛选、重启提示条、QuickLook 4 适配器；
//   3. hotkeys     — 38+ 全局快捷键健康概览、7 域分组录制/清空/冲突告警、全局排除应用编辑器；
//   4. workflows   — GPU 渐变 Hero、超级面板直达、5 内置预设 + 自定义动作流新建/启停/运行/删除；
//   5. stats       — 今日/7天/30天/累计 KPI、单一强调色物理键盘热力图、每日趋势柱状图、Top 10；
//   6. performance — 4 硬件进程画像卡、立即释放闲置内存、跨硬件自适应资源治理策略清单；
//   7. about       — 品牌信息、检查/下载/安装更新、更新日志弹窗、隐私心跳透明预览、GPL-3.0 声明。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::Ordering;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgb, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::normalize_plugin_id;

use super::{
    flat_trash_button, icon_button, metric_tile, selectable_chip, std_button, t3k_btn_icon,
    ActiveModal, SettingsAppView,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::theme_bridge::{detect_system_dark_mode, hex_alpha, GpuiPalette, ACCENT_PRESETS};
use crate::ui_primitives::{
    brand_logo_badge, elevated_card, flat_divider, gradient_hero_card, kbd_cap, kbd_combo,
    mono_nav_icon, pipeline_flow_chips, pulsing_status_pill, section_heading, segmented_item,
    segmented_track, status_pill, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL,
};
use crate::window_shell::current_working_set_mb;

/// 15 个内置功能模块静态目录元信息（与 C++ plugins.getAll 返回合并，离线亦可完整浏览）
struct BuiltinModuleSpec {
    id: &'static str,
    page_id: Option<&'static str>,
    domain: &'static str,
    name_zh: &'static str,
    desc_zh: &'static str,
    icon: &'static str,
}

const BUILTIN_MODULES: &[BuiltinModuleSpec] = &[
    // 域 1：效率捕捉与识字
    BuiltinModuleSpec { id: "capture", page_id: Some("capture"), domain: "capture", name_zh: "截图、贴图与录屏", desc_zh: "Direct2D 智能窗口吸附截图、多组置顶贴图、离线 OCR 与演播室录屏", icon: "camera" },
    BuiltinModuleSpec { id: "clipboard", page_id: Some("clipboard"), domain: "capture", name_zh: "历史剪贴板", desc_zh: "5000 条持久化剪贴板历史、顺序粘贴队列与隐私密码避让", icon: "clipboard-list" },
    BuiltinModuleSpec { id: "todo", page_id: Some("todo"), domain: "capture", name_zh: "待办清单 (To Do)", desc_zh: "独立任务栏固定原生待办应用、WAL 持久存储与 Microsoft To Do 无损导入", icon: "square-check" },
    // 域 2：输入、手势与窗口掌控
    BuiltinModuleSpec { id: "gesture", page_id: Some("gesture"), domain: "input", name_zh: "鼠标手势与触发角", desc_zh: "分应用作用域手势、17 鼠标滚轮摇杆触发器与屏幕四角快捷触发", icon: "mouse" },
    BuiltinModuleSpec { id: "text_expander", page_id: Some("text_expander"), domain: "input", name_zh: "快捷短语展开", desc_zh: "自定义缩写自动展开、15 枚动态宏模板与密码管理器安全避让", icon: "text-cursor-input" },
    BuiltinModuleSpec { id: "window_manager", page_id: Some("window_manager"), domain: "input", name_zh: "窗口管理 (WindowKit)", desc_zh: "SnapZones 磁吸分屏、Workspaces 工作区快照、Quick Switch 切窗与置顶", icon: "layout-grid" },
    BuiltinModuleSpec { id: "keyboard_remapper", page_id: Some("keyboard_remapper"), domain: "input", name_zh: "键盘映射与超键层", desc_zh: "分应用单键/组合键映射与 CapsLock 人体工学导航层", icon: "keyboard-remap" },
    // 域 3：全盘检索与文件增强
    BuiltinModuleSpec { id: "search", page_id: Some("search"), domain: "files", name_zh: "全局快速搜索", desc_zh: "NTFS MFT 全盘检索、正文搜索、拼音匹配与按需启停内存治理", icon: "search" },
    BuiltinModuleSpec { id: "dialog_enhancer", page_id: Some("dialog_enhancer"), domain: "files", name_zh: "文件对话框助手", desc_zh: "打开/保存对话框收藏导航条、内嵌即打即搜与分应用路径记忆", icon: "folder-symlink" },
    BuiltinModuleSpec { id: "file_locksmith", page_id: Some("file_locksmith"), domain: "files", name_zh: "文件占用解锁", desc_zh: "右键菜单快速定位并解除被进程锁定的文件或文件夹", icon: "lock-open" },
    BuiltinModuleSpec { id: "quick_look", page_id: None, domain: "files", name_zh: "空格快速预览 (QuickLook)", desc_zh: "在资源管理器与第三方文件管理器中按空格瞬间预览文档、代码与图像", icon: "eye" },
    BuiltinModuleSpec { id: "picasa_viewer", page_id: Some("picasa_viewer"), domain: "files", name_zh: "Picasa 极速看图器", desc_zh: "经典无边框悬浮看图体验，支持 41 种常见/RAW/HDR 图像格式", icon: "image" },
    // 域 4：演示呈现与远程护航
    BuiltinModuleSpec { id: "keycast", page_id: Some("keycast"), domain: "present", name_zh: "按键回显 (Keycast)", desc_zh: "演示、教学与录屏期间实时渲染机械键帽组合键 HUD", icon: "keyboard" },
    BuiltinModuleSpec { id: "spotlight", page_id: Some("spotlight"), domain: "present", name_zh: "聚光灯与鼠标特效", desc_zh: "双击 Ctrl 聚光灯/电影缩放、10 款点击水波纹与 9 款光标流光", icon: "sparkles" },
    BuiltinModuleSpec { id: "remote_boost", page_id: Some("remote_boost"), domain: "present", name_zh: "远程控制增强", desc_zh: "远控会话热键直通隧道、输入法净化与一键释放卡键急救", icon: "cast" },
];

/// 按后端热键名称归类到 7 大业务域
fn classify_hotkey_domain(name: &str) -> (&'static str, &'static str) {
    let lower = name.to_ascii_lowercase();
    if lower.contains("pin") {
        ("pin", "贴图管理")
    } else if lower.contains("ocr") || lower.contains("translate") {
        ("ocr", "识字与翻译")
    } else if lower.contains("clipboard") || lower.contains("paste queue") {
        ("clipboard", "历史剪贴板与粘贴队列")
    } else if lower.contains("search") || lower.contains("windowkit") || lower.contains("dialog") {
        ("search_wm", "搜索、窗口与对话框")
    } else if lower.contains("keycast") || lower.contains("spotlight") || lower.contains("gesture") {
        ("present", "演示特效与手势")
    } else if lower.contains("workflow") || lower.contains("super") || lower.contains("todo") {
        ("workflow", "动作流与待办")
    } else {
        ("capture", "截图与录屏")
    }
}

/// 动作流内置 5 条预设兜底（严格对齐 C++ preset.* ID）
fn fallback_builtin_workflows() -> Vec<Value> {
    vec![
        json!({
            "id": "preset.translate_replace",
            "name": "无弹窗原位翻译替换",
            "description": "选中文本即刻双语互译并经剪贴板护栏静默回填（只读应用自动降级悬浮译文窗）",
            "enabled": true,
            "builtinPreset": true,
            "input": "selected_text",
            "steps": ["trim_text", "translate"],
            "output": "replace_inplace",
            "hotkey": "Alt+Shift+X"
        }),
        json!({
            "id": "preset.clean_pdf_copy",
            "name": "去除 PDF 换行并净化复制",
            "description": "自动合并 PDF 与网页硬换行与多余空白，输出干净段落直接写入剪贴板",
            "enabled": true,
            "builtinPreset": true,
            "input": "selected_text",
            "steps": ["clean_newlines", "normalize_spaces"],
            "output": "copy_clipboard",
            "hotkey": ""
        }),
        json!({
            "id": "preset.capture_ocr_copy",
            "name": "框选一步识字并复制",
            "description": "拉起截图选区后直连离线 PP-OCR 高精度识别，零弹窗写入剪贴板",
            "enabled": true,
            "builtinPreset": true,
            "input": "region_capture",
            "steps": ["trim_text"],
            "output": "copy_clipboard",
            "hotkey": ""
        }),
        json!({
            "id": "preset.capture_ocr_translate",
            "name": "框选一步原位译图",
            "description": "对屏幕任意外语区域离线识字并悬浮展示双语对照译文",
            "enabled": true,
            "builtinPreset": true,
            "input": "region_capture",
            "steps": ["translate"],
            "output": "popup_translate",
            "hotkey": ""
        }),
        json!({
            "id": "preset.selection_to_todo",
            "name": "选中内容一键转待办",
            "description": "自动捕获选中文本或文件路径，瞬间追加至 Tools3000 To Do「我的一天」",
            "enabled": true,
            "builtinPreset": true,
            "input": "smart_auto",
            "steps": ["trim_text"],
            "output": "send_to_todo",
            "hotkey": ""
        }),
    ]
}

fn workflow_token_zh(tok: &str) -> &'static str {
    match tok {
        "selected_text" => "选中文本",
        "selected_files" => "选中文件",
        "clipboard" => "剪贴板内容",
        "region_capture" => "框选截屏",
        "smart_auto" => "智能上下文",
        "trim_text" => "修剪首尾空白",
        "clean_newlines" => "合并硬换行",
        "normalize_spaces" => "空白归一化",
        "to_uppercase" => "转大写",
        "to_lowercase" => "转小写",
        "url_encode" => "URL 编码",
        "url_decode" => "URL 解码",
        "base64_encode" => "Base64 编码",
        "base64_decode" => "Base64 解码",
        "extract_urls" => "提取链接",
        "translate" => "智能翻译",
        "replace_inplace" => "原位静默替换",
        "popup_translate" => "悬浮译文窗",
        "copy_clipboard" => "写入剪贴板",
        "web_search" => "网页检索",
        "pin_clipboard" => "桌面贴图",
        "send_to_todo" => "写入 To Do",
        "toast" => "轻提示展示",
        _ => "自定义步骤",
    }
}

impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 常规设置专属工作台 (general)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_general_page(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme_cards: &[(&str, &str, bool, bool)] = &[
            ("system", "跟随系统", false, true),
            ("light", "浅色模式", false, false),
            ("dark", "深色模式", true, false),
        ];
        let active_accent_label = ACCENT_PRESETS
            .iter()
            .find(|s| s.id == self.accent)
            .map(|s| s.label_zh)
            .unwrap_or("沉静蓝");

        let data_dir = self
            .domains
            .get("general")
            .and_then(|v| v.get("dataDirectory"))
            .and_then(Value::as_str)
            .unwrap_or("%APPDATA%\\Tools3000")
            .to_string();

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
        let fm_custom_exe = self
            .file_manager_config
            .get("customExePath")
            .or_else(|| self.file_manager_config.pointer("/config/customExePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fm_detected: Vec<Value> = self
            .file_manager_config
            .get("detected")
            .or_else(|| self.file_manager_config.get("detectedManagers"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        v_flex()
            .gap(px(16.0))
            // 1. 外观与材质（Arke 精致中性主题小方卡 + 单行 20px 强调色点）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(14.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("外观与材质"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("深浅纯中性纸张双主题与 6 款工程强调色全域即时联动")),
                            )
                            .child(
                                std_button("gen-reopen-onboarding", "重开新手引导", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("compass"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_onboarding_modal(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .children(theme_cards.iter().map(|(mid, label, is_dark, is_split)| {
                                let selected = self.theme_mode == *mid;
                                let mode_id = (*mid).to_string();
                                let render_mini_pane = |dark_side: bool| {
                                    let frame_bg = if dark_side { rgb(0x101012) } else { rgb(0xF3F3F3) };
                                    let paper_bg = if dark_side { rgb(0x18191B) } else { rgb(0xFBFBFB) };
                                    let card_bg = if dark_side { rgb(0x1F2024) } else { rgb(0xFFFFFF) };
                                    let line_col = if dark_side { rgb(0x3F3F46) } else { rgb(0xD4D4D4) };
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
                                        h_flex()
                                            .h(px(48.0))
                                            .w_full()
                                            .rounded(px(5.0))
                                            .overflow_hidden()
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .child(render_mini_pane(*is_dark))
                                            .when(*is_split, |r| r.child(render_mini_pane(true))),
                                    )
                                    .child(
                                        h_flex()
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
                                                    .text_size(px(12.5))
                                                    .font_weight(if selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                    .text_color(if selected { pal.accent_text } else { pal.text_primary })
                                                    .child(*label),
                                            ),
                                    )
                            })),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(pal.text_primary).child("主题强调色"))
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .children(ACCENT_PRESETS.iter().map(|spec| {
                                        let active = self.accent == spec.id;
                                        let aid_s = spec.id.to_string();
                                        let dot_hex = if pal.dark { spec.dark_hex } else { spec.hex };
                                        let tip_lbl = spec.label_zh;
                                        div()
                                            .id(SharedString::from(format!("accent-{}", spec.id)))
                                            .size(px(26.0))
                                            .rounded(px(99.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .when(active, |el| el.border_2().border_color(rgb(dot_hex)))
                                            .when(!active, |el| {
                                                el.border_1()
                                                    .border_color(gpui_kit::transparent_black())
                                                    .hover(move |s| s.border_color(pal.border_strong))
                                            })
                                            .tooltip(move |w, cx| Tooltip::new(tip_lbl).build(w, cx))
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
                                            .child(div().size(px(18.0)).rounded(px(99.0)).bg(rgb(dot_hex)))
                                    }))
                                    .child(
                                        div()
                                            .pl(px(6.0))
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(active_accent_label),
                                    ),
                            ),
                    ),
            )
            // 2. 默认文件管理器协同卡片（中性白底细描边芯片组，零蓝块）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("默认文件管理器协同"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(
                                        if fm_mode.eq_ignore_ascii_case("custom") && !fm_custom_exe.is_empty() {
                                            format!("当前自定义程序：{fm_custom_exe}")
                                        } else if !fm_effective_name.is_empty() {
                                            format!("当前生效：{fm_effective_name}（用于秒搜、截图历史与目录定位打开）")
                                        } else {
                                            format!("当前模式：{fm_mode}（用于秒搜、截图历史与目录定位打开）")
                                        },
                                    )),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("fm-browse-exe", "浏览自定义 EXE", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("folder"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text = Some(("独立预览模式无法浏览本地程序".into(), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                let q = this.pending_action_results.clone();
                                                let dirty = this.async_dirty.clone();
                                                call_rpc("settings", "general.browseFileManagerExe", json!({}), move |v| {
                                                    if let Ok(mut g) = q.lock() {
                                                        g.push(("_fm_browse_exe".to_string(), v));
                                                    }
                                                    dirty.store(true, Ordering::Release);
                                                });
                                            })),
                                    )
                                    .child(
                                        std_button("fm-test-open", "测试打开", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("external-link"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "general.testFileManager",
                                                    json!({}),
                                                    "已使用当前配置的文件管理器打开测试目录".into(),
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .children(
                                [
                                    ("auto", "自动探测已安装第三方", None),
                                    ("explorer", "Windows 资源管理器", Some("explorer")),
                                    ("totalcmd", "Total Commander", Some("totalcmd")),
                                    ("dopus", "Directory Opus", Some("dopus")),
                                    ("onecommander", "OneCommander", Some("onecommander")),
                                    ("files", "Files App", Some("files")),
                                ]
                                .into_iter()
                                .map(|(id, lbl, preset_opt)| {
                                    let active = match preset_opt {
                                        None => fm_mode.eq_ignore_ascii_case("auto"),
                                        Some(pid) => {
                                            fm_mode.eq_ignore_ascii_case("preset")
                                                && fm_preset_id.eq_ignore_ascii_case(pid)
                                        }
                                    };
                                    let detected = preset_opt.is_some_and(|pid| {
                                        fm_detected.iter().any(|d| {
                                            d.get("id")
                                                .and_then(Value::as_str)
                                                .map(|s| s.eq_ignore_ascii_case(pid))
                                                .unwrap_or(false)
                                                && d.get("installed").and_then(Value::as_bool).unwrap_or(true)
                                        })
                                    });
                                    selectable_chip(
                                        SharedString::from(format!("fm-mode-{id}")),
                                        if detected { format!("{lbl} · 已探测") } else { lbl.to_string() },
                                        active,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let payload = match preset_opt {
                                            None => json!({ "mode": "auto" }),
                                            Some(pid) => json!({ "mode": "preset", "presetId": pid }),
                                        };
                                        this.invoke_host_action_and_refresh(
                                            "general.updateFileManagerConfig",
                                            payload,
                                            format!("已切换默认文件管理器为：{lbl}"),
                                            "general",
                                            cx,
                                        );
                                    }))
                                }),
                            ),
                    ),
            )
            // 3. 界面渲染引擎热切卡片 + 数据目录信息（中性分段器）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("界面渲染引擎"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(format!(
                                        "{} · {} · 当前宿主内存 {:.1} MB",
                                        self.diag.gpu.primary_adapter_name,
                                        if self.diag.warp_env_hint_applied { "WARP 软渲染" } else { "D3D11 硬件加速" },
                                        current_working_set_mb()
                                    ))),
                            )
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item(
                                            "engine-gpui",
                                            "GPUI 0.3 原生",
                                            self.configured_engine == "gpui",
                                            26.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.switch_ui_engine("gpui", cx);
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            "engine-webview2",
                                            "WebView2 经典",
                                            self.configured_engine == "webview2",
                                            26.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.switch_ui_engine("webview2", cx);
                                        })),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("hard-drive", 14.0).text_color(pal.text_muted))
                                    .child(div().text_size(px(12.2)).text_color(pal.text_secondary).child(format!("配置与数据目录：{data_dir}"))),
                            )
                            .child(
                                std_button("gen-open-datadir", "打开目录", BTN_H_COMPACT)
                                    .ghost()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action(
                                            "capture.openSaveDirectory",
                                            json!({ "path": data_dir }),
                                            "已打开 Tools3000 配置数据目录".into(),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 4. 完整三通道云端备份与加密同步工作台
            .child(self.render_cloud_backup_card(pal, is_narrow, cx))
            // 5. 全局免打扰排除应用列表管理
            .child(self.render_global_exclusions_card(pal, cx))
    }

    fn render_cloud_backup_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let providers: &[(&str, &str)] = &[
            ("folder", "同步盘文件夹"),
            ("webdav", "WebDAV 网盘"),
            ("s3", "S3 / R2 / OSS"),
        ];

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("三通道云端配置备份与加密同步"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(
                                self.backup_last_status
                                    .clone()
                                    .unwrap_or_else(|| "支持本地同步盘 / WebDAV / S3·R2·OSS，端到端 AES-256-GCM 加密".into()),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().text_size(px(12.2)).text_color(pal.text_secondary).child("启用云备份"))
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
            // 三通道中性灰白分段切换条（彻底消灭超宽刺眼蓝条）
            .child(
                segmented_track(pal)
                    .w_full()
                    .children(providers.iter().map(|(pid, lbl)| {
                        let active = self.backup_provider == *pid;
                        let next_p = (*pid).to_string();
                        segmented_item(
                            SharedString::from(format!("bak-prov-{pid}")),
                            *lbl,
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
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.backup_folder_input).cleanable(true)))
                            .child(
                                std_button("bak-browse-dir", "选择目录...", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("folder-open"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some(("独立预览模式无法打开目录选择器".into(), true));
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
                                std_button("bak-open-local", "打开目录", BTN_H_STANDARD)
                                    .ghost()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let dir = this.backup_folder_input.read(cx).value().trim().to_string();
                                        if dir.is_empty() {
                                            this.toast_text = Some(("请先选择或填写本地同步盘目录".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        this.invoke_host_action(
                                            "capture.openSaveDirectory",
                                            json!({ "path": dir }),
                                            "已打开本地备份文件夹".into(),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .when(!self.backup_detected_folders.is_empty(), |col| {
                        col.child(
                            h_flex()
                                .gap(px(6.0))
                                .flex_wrap()
                                .items_center()
                                .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("自动探测到的同步盘："))
                                .children(self.backup_detected_folders.iter().enumerate().map(|(idx, f)| {
                                    let name = f
                                        .get("label")
                                        .or_else(|| f.get("name"))
                                        .and_then(Value::as_str)
                                        .unwrap_or("同步盘");
                                    let path = f.get("path").and_then(Value::as_str).unwrap_or("").to_string();
                                    std_button(SharedString::from(format!("bak-det-{idx}")), name.to_string(), BTN_H_COMPACT)
                                        .outline()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let p = path.clone();
                                            this.backup_folder_input.update(cx, |st, cx| st.set_value(p, window, cx));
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
                            .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("WebDAV 服务器地址 (URL)"))
                            .child(Input::new(&self.backup_webdav_url_input).cleanable(true)),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("用户名"))
                                    .child(Input::new(&self.backup_webdav_user_input).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("应用专用凭证"))
                                    .child(Input::new(&self.backup_webdav_pass_input).cleanable(true).mask_toggle()),
                            ),
                    )
                    .into_any_element(),
                _ => v_flex()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("Endpoint 端点地址"))
                                    .child(Input::new(&self.backup_s3_endpoint_input).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .w(if is_narrow { px(260.0) } else { px(180.0) })
                                    .gap(px(4.0))
                                    .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("Region 区域"))
                                    .child(Input::new(&self.backup_s3_region_input).cleanable(true)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("Bucket 存储桶"))
                                    .child(Input::new(&self.backup_s3_bucket_input).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("Prefix 对象前缀"))
                                    .child(Input::new(&self.backup_s3_prefix_input).cleanable(true)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("Access Key ID"))
                                    .child(Input::new(&self.backup_s3_ak_input).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("Secret Access Key"))
                                    .child(Input::new(&self.backup_s3_sk_input).cleanable(true).mask_toggle()),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(12.5)).text_color(pal.text_secondary).child("使用 Path-Style 路径寻址（MinIO / 自建对象存储建议开启）"))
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
            // 端到端加密与保留策略（扁平细线分隔，零盒中套盒）
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .gap(px(9.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("shield", 14.0).text_color(pal.text_secondary))
                                    .child(div().text_size(px(12.8)).font_weight(FontWeight::SEMIBOLD).child("AES-256-GCM 端到端加密备份")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(14.0))
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(div().text_size(px(12.0)).text_color(pal.text_secondary).child("退出自动备份"))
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
                                        Switch::new("bak-encrypt-sw")
                                            .checked(self.backup_encrypt)
                                            .on_change(cx.listener(|this, checked, _, cx| {
                                                this.backup_encrypt = *checked;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .when(self.backup_encrypt, |col| {
                        col.child(Input::new(&self.backup_passphrase_input).cleanable(true).mask_toggle())
                    }),
            )
            // 操作按钮条（唯一主色按钮「保存备份配置」，其余中性描边）
            .child(
                h_flex()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(
                        std_button("bak-save-btn", "保存备份配置", BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("check"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let payload = this.build_backup_payload(cx);
                                this.invoke_host_action_and_refresh(
                                    "backup.saveSettings",
                                    payload,
                                    "云端备份配置已保存",
                                    "general",
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("bak-test-btn", "测试连接", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("globe"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let payload = this.build_backup_payload(cx);
                                this.invoke_host_action(
                                    "backup.testConnection",
                                    payload,
                                    "云端备份通道连接测试成功".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("bak-run-now-btn", "立即备份", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("upload"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action_and_refresh(
                                    "backup.backupNow",
                                    json!({}),
                                    "已完成本次配置云端快照备份",
                                    "general",
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("bak-list-snaps", "拉取云端快照", BTN_H_STANDARD)
                            .ghost()
                            .icon(t3k_btn_icon("history"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let payload = this.build_backup_payload(cx);
                                this.fetch_rpc_into("_backup_snapshots", "backup.listSnapshots", payload, cx);
                                this.toast_text = Some(("正在拉取远端配置快照列表...".into(), false));
                                cx.notify();
                            })),
                    ),
            )
            // 已拉取的云端快照列表（1px 扁平无嵌套行）
            .when(!self.backup_snapshots.is_empty(), |col| {
                col.child(
                    v_flex()
                        .pt(px(4.0))
                        .child(flat_divider(pal))
                        .child(
                            div()
                                .py(px(8.0))
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_muted)
                                .child(format!("可用云端快照 ({})", self.backup_snapshots.len())),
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
                                .unwrap_or(&sid);
                            let mod_time = snap
                                .get("modifiedAtIso")
                                .or_else(|| snap.get("createdAt"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let title = if !mod_time.is_empty() && !file_name.is_empty() && file_name != mod_time {
                                format!("{file_name} · {mod_time}")
                            } else if !file_name.is_empty() {
                                file_name.to_string()
                            } else {
                                mod_time.to_string()
                            };
                            let sid_btn = sid.clone();
                            h_flex()
                                .h(px(36.0))
                                .px(px(6.0))
                                .rounded(px(R_CONTROL))
                                .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(lucide_svg("archive", 14.0).text_color(pal.text_muted))
                                        .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(title)),
                                )
                                .child(
                                    std_button(SharedString::from(format!("bak-restore-{i}")), "恢复此快照", BTN_H_COMPACT)
                                        .outline()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let pass = this.backup_passphrase_input.read(cx).value().to_string();
                                            this.invoke_host_action_and_refresh(
                                                "backup.restoreSnapshot",
                                                json!({ "snapshotId": sid_btn, "passphrase": pass }),
                                                "已从云端快照恢复配置",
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
        json!({
            "enabled": self.backup_enabled,
            "provider": self.backup_provider,
            "autoBackupOnExit": self.backup_auto_on_exit,
            "keepCount": self.backup_keep_count,
            "encryptionEnabled": self.backup_encrypt,
            "folderPath": self.backup_folder_input.read(cx).value().trim().to_string(),
            "webdavUrl": self.backup_webdav_url_input.read(cx).value().trim().to_string(),
            "webdavUsername": self.backup_webdav_user_input.read(cx).value().trim().to_string(),
            "webdavPassword": self.backup_webdav_pass_input.read(cx).value().to_string(),
            "s3Endpoint": self.backup_s3_endpoint_input.read(cx).value().trim().to_string(),
            "s3Region": self.backup_s3_region_input.read(cx).value().trim().to_string(),
            "s3Bucket": self.backup_s3_bucket_input.read(cx).value().trim().to_string(),
            "s3Prefix": self.backup_s3_prefix_input.read(cx).value().trim().to_string(),
            "s3AccessKeyId": self.backup_s3_ak_input.read(cx).value().trim().to_string(),
            "s3SecretKey": self.backup_s3_sk_input.read(cx).value().to_string(),
            "s3ForcePathStyle": self.backup_s3_path_style,
            "encryptionPassphrase": self.backup_passphrase_input.read(cx).value().to_string(),
        })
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
                v_flex()
                    .gap(px(2.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("全局免打扰排除应用名单"))
                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("当以下进程位于前台时，自动静默全局热键与输入钩子（如全屏竞技游戏、专业软件）")),
            )
            .child(
                h_flex()
                    .gap(px(8.0))
                    .child(div().flex_1().child(Input::new(&self.global_excl_input).cleanable(true)))
                    .child(
                        std_button("add-global-excl", "添加排除进程", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("plus"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let proc_name = this.global_excl_input.read(cx).value().trim().to_string();
                                if proc_name.is_empty() {
                                    this.toast_text = Some(("请先输入要排除的进程名（如 cs2.exe）".into(), true));
                                    cx.notify();
                                    return;
                                }
                                if !this.global_exclusions.iter().any(|p| p.eq_ignore_ascii_case(&proc_name)) {
                                    this.global_exclusions.push(proc_name);
                                }
                                let next_list = this.global_exclusions.clone();
                                this.global_excl_input.update(cx, |s, cx| s.set_value("", window, cx));
                                this.invoke_host_action(
                                    "hotkey.setGlobalExclusions",
                                    json!({ "apps": next_list }),
                                    "已更新全局免打扰排除应用列表".into(),
                                    cx,
                                );
                                cx.notify();
                            })),
                    ),
            )
            .child(if self.global_exclusions.is_empty() {
                div()
                    .text_size(px(12.0))
                    .text_color(pal.text_muted)
                    .child("暂无自定义排除应用；在上方输入进程名（例如 game.exe）即可添加")
                    .into_any_element()
            } else {
                v_flex()
                    .child(flat_divider(pal))
                    .children(self.global_exclusions.iter().enumerate().map(|(i, app)| {
                        let app_rm = app.clone();
                        h_flex()
                            .h(px(34.0))
                            .px(px(6.0))
                            .rounded(px(R_CONTROL))
                            .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                            .hover(move |s| s.bg(pal.wash))
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(lucide_svg("shield", 13.5).text_color(pal.text_muted))
                                    .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(app.clone())),
                            )
                            .child(
                                flat_trash_button(
                                    SharedString::from(format!("rm-gexcl-{i}")),
                                    "移除此排除应用",
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.global_exclusions.retain(|a| !a.eq_ignore_ascii_case(&app_rm));
                                    let next_list = this.global_exclusions.clone();
                                    this.invoke_host_action(
                                        "hotkey.setGlobalExclusions",
                                        json!({ "apps": next_list }),
                                        "已移除全局排除应用".into(),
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
    // 2. 功能模块中心 (plugins) — 4 大业务域 15 内置模块 + QuickLook 4 适配器
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_plugins_page(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let domains: &[(&str, &str)] = &[
            ("capture", "捕捉、记录与个人效率"),
            ("input", "输入增强、手势与窗口掌控"),
            ("files", "全盘检索、文件交互与看图"),
            ("present", "演示辅助与远程护航"),
        ];
        let total_count = BUILTIN_MODULES.len();
        let enabled_count = BUILTIN_MODULES
            .iter()
            .filter(|m| self.active_plugins.contains(&normalize_plugin_id(m.id)))
            .count();

        let ql_adapters: &[(&str, &str)] = &[
            ("totalCommander", "Total Commander"),
            ("coodesker", "Directory Opus / 酷呆桌面"),
            ("oneCommander", "OneCommander"),
            ("arke", "Files / Arke 文件管理器"),
        ];

        v_flex()
            .gap(px(16.0))
            // 重启提示横幅（当后端标记 restartRequired 时显式提醒）
            .when(self.plugins_restart_required, |col| {
                col.child(
                    h_flex()
                        .p(px(12.0))
                        .rounded(px(R_CARD))
                        .bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(lucide_svg("circle-alert", 16.0).text_color(pal.accent_text))
                                .child(div().text_size(px(12.8)).font_weight(FontWeight::SEMIBOLD).child("部分底层模块变更需要重启 Tools3000 主程序后完全生效")),
                        )
                        .child(
                            std_button("plugins-restart-app", "立即重启生效", BTN_H_COMPACT)
                                .primary()
                                .icon(t3k_btn_icon("refresh-cw"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action("app.restart", json!({}), "正在重启 Tools3000...".into(), cx);
                                })),
                        ),
                )
            })
            // 顶部统计与中性分段筛选栏（零蓝块）
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        segmented_track(pal).children([
                            ("all", format!("全部 ({total_count})")),
                            ("enabled", format!("已启用 ({enabled_count})")),
                            ("disabled", format!("已停用 ({})", total_count.saturating_sub(enabled_count))),
                        ].into_iter().map(|(fid, lbl)| {
                            let active = self.plugins_filter == fid;
                            segmented_item(
                                SharedString::from(format!("plg-flt-{fid}")),
                                lbl,
                                active,
                                26.0,
                                pal,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.plugins_filter = fid;
                                cx.notify();
                            }))
                        })),
                    )
                    .child(
                        std_button("plg-refresh", "刷新模块状态", BTN_H_COMPACT)
                            .ghost()
                            .icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fetch_domain_for_page("plugins", cx);
                            })),
                    ),
            )
            // 4 大业务域完整分组卡片
            .children(domains.iter().filter_map(|(dom_id, dom_title)| {
                let items: Vec<&BuiltinModuleSpec> = BUILTIN_MODULES
                    .iter()
                    .filter(|m| m.domain == *dom_id)
                    .filter(|m| {
                        let en = self.active_plugins.contains(&normalize_plugin_id(m.id));
                        match self.plugins_filter {
                            "enabled" => en,
                            "disabled" => !en,
                            _ => true,
                        }
                    })
                    .collect();
                if items.is_empty() {
                    return None;
                }
                Some(
                    v_flex()
                        .gap(px(7.0))
                        .child(section_heading(*dom_title, pal))
                        .child(
                            elevated_card(pal).overflow_hidden().children(items.into_iter().enumerate().map(|(idx, m)| {
                                let norm_id = normalize_plugin_id(m.id);
                                let enabled = self.active_plugins.contains(&norm_id);
                                let mod_id = m.id;
                                let page_target = m.page_id;
                                let is_ql = m.id == "quick_look";

                                v_flex()
                                    .w_full()
                                    .px(px(16.0))
                                    .py(px(12.0))
                                    .when(idx > 0, |el| el.border_t_1().border_color(pal.divider))
                                    .gap(px(10.0))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                h_flex()
                                                    .flex_1()
                                                    .min_w(px(220.0))
                                                    .gap(px(10.0))
                                                    .items_center()
                                                    .child(mono_nav_icon(m.icon, enabled, pal, 16.0))
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .gap(px(2.0))
                                                            .child(
                                                                h_flex()
                                                                    .gap(px(7.0))
                                                                    .items_center()
                                                                    .child(div().text_size(px(13.2)).font_weight(FontWeight::SEMIBOLD).child(m.name_zh))
                                                                    .child(status_pill(
                                                                        if enabled { pal.success } else { pal.text_muted },
                                                                        if enabled { "运行中" } else { "已停用" },
                                                                        pal,
                                                                    )),
                                                            )
                                                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(m.desc_zh)),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .when(enabled && page_target.is_some(), |r| {
                                                        let target = page_target.unwrap();
                                                        r.child(
                                                            std_button(SharedString::from(format!("plg-go-{mod_id}")), "配置", BTN_H_COMPACT)
                                                                .outline()
                                                                .icon(t3k_btn_icon("arrow-up-right"))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.navigate(target, None, cx);
                                                                })),
                                                        )
                                                    })
                                                    .child(
                                                        Switch::new(SharedString::from(format!("plg-sw-{mod_id}")))
                                                            .checked(enabled)
                                                            .on_change(cx.listener(move |this, checked, _, cx| {
                                                                this.set_plugin_enabled(mod_id, *checked, cx);
                                                            })),
                                                    ),
                                            ),
                                    )
                                    // QuickLook 4 第三方文件管理器适配开关（扁平细线分隔，彻底去除双层盒中套盒）
                                    .when(is_ql && enabled, |card| {
                                        card.child(
                                            v_flex()
                                                .pl(px(28.0))
                                                .gap(px(6.0))
                                                .child(flat_divider(pal))
                                                .child(
                                                    div()
                                                        .pt(px(2.0))
                                                        .text_size(px(11.8))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child("第三方文件管理器空格预览适配"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .when(is_narrow, |d| d.flex_col())
                                                        .when(!is_narrow, |d| d.flex_row().flex_wrap())
                                                        .gap(px(14.0))
                                                        .children(ql_adapters.iter().map(|(key, lbl)| {
                                                            let checked = self
                                                                .quicklook_adapters
                                                                .get(*key)
                                                                .and_then(Value::as_bool)
                                                                .unwrap_or(true);
                                                            let k_str = *key;
                                                            h_flex()
                                                                .gap(px(8.0))
                                                                .items_center()
                                                                .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child(*lbl))
                                                                .child(
                                                                    Switch::new(SharedString::from(format!("ql-ad-{k_str}")))
                                                                        .checked(checked)
                                                                        .on_change(cx.listener(move |this, next_c, _, cx| {
                                                                            if let Some(obj) = this.quicklook_adapters.as_object_mut() {
                                                                                obj.insert(k_str.to_string(), json!(*next_c));
                                                                            }
                                                                            this.invoke_host_action(
                                                                                "quicklook.updateSettings",
                                                                                json!({ k_str: *next_c }),
                                                                                format!("已更新 QuickLook 适配：{lbl}"),
                                                                                cx,
                                                                            );
                                                                            cx.notify();
                                                                        })),
                                                                )
                                                        })),
                                                ),
                                        )
                                    })
                            })),
                        ),
                )
            }))
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 快捷键一览工作台 (hotkeys) — 38+ 热键健康概览 + 7 域分组录制/清空
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_hotkeys_page(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items: Vec<Value> = if !self.hotkeys_list.is_empty() {
            self.hotkeys_list.clone()
        } else {
            // 离线预览展示全量核心热键骨架
            [
                ("Screenshot", "F1"),
                ("Repeat Last Capture", "Shift+F1"),
                ("Pin Paste", "F3"),
                ("Pin Toggle", "Shift+F3"),
                ("Pin Hide All", "Ctrl+Shift+F3"),
                ("OCR", "Alt+O"),
                ("Translate Selection", "Alt+T"),
                ("Translate In-Place", "Alt+Shift+T"),
                ("Toggle Clipboard", "Alt+V"),
                ("Paste Queue Next", "Alt+Q"),
                ("Toggle Search", "Alt+Space"),
                ("Search In Current Folder", "Ctrl+Alt+Space"),
                ("WindowKit: Open Workspace Hub", "Ctrl+Alt+W"),
                ("Toggle Keycast", "Ctrl+Alt+K"),
                ("Toggle Spotlight", "Double+Ctrl"),
                ("Pause Gestures", "Ctrl+Alt+Shift+W"),
            ]
            .into_iter()
            .map(|(n, sc)| json!({ "name": n, "shortcut": sc, "registered": true, "conflict": false }))
            .collect()
        };

        let mut active_cnt = 0usize;
        let mut conflict_cnt = 0usize;
        let mut unbound_cnt = 0usize;
        for it in &items {
            let sc = it.get("shortcut").and_then(Value::as_str).unwrap_or("").trim();
            let cf = it.get("conflict").and_then(Value::as_bool).unwrap_or(false);
            if cf {
                conflict_cnt += 1;
            } else if sc.is_empty() {
                unbound_cnt += 1;
            } else {
                active_cnt += 1;
            }
        }

        let domain_tabs: &[(&str, &str)] = &[
            ("all", "全部热键"),
            ("capture", "截图与录屏"),
            ("pin", "贴图管理"),
            ("ocr", "识字与翻译"),
            ("clipboard", "剪贴板"),
            ("search_wm", "搜索与窗口"),
            ("present", "演示与手势"),
            ("workflow", "动作流与待办"),
        ];

        // 分组归集
        let mut grouped: Vec<(&'static str, Vec<Value>)> = Vec::new();
        for it in items {
            let name = it.get("name").and_then(Value::as_str).unwrap_or("");
            let (dom_key, dom_title) = classify_hotkey_domain(name);
            if self.hotkey_filter_domain != "all" && self.hotkey_filter_domain != dom_key {
                continue;
            }
            if let Some(sec) = grouped.iter_mut().find(|(t, _)| *t == dom_title) {
                sec.1.push(it);
            } else {
                grouped.push((dom_title, vec![it]));
            }
        }

        v_flex()
            .gap(px(14.0))
            // 4 张扁平健康概览 KPI 卡（不再盒中套盒）
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(metric_tile("已生效热键", format!("{active_cnt} 条"), None, true, pal))
                    .child(metric_tile("冲突告警", format!("{conflict_cnt} 条"), None, conflict_cnt > 0, pal))
                    .child(metric_tile("未绑定", format!("{unbound_cnt} 条"), None, false, pal))
                    .child(metric_tile("全局排除应用", format!("{} 个", self.global_exclusions.len()), None, false, pal)),
            )
            // 域筛选芯片条 + 操作按钮（零大蓝块）
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .children(domain_tabs.iter().map(|(did, lbl)| {
                                let active = self.hotkey_filter_domain == *did;
                                selectable_chip(
                                    SharedString::from(format!("hk-dom-{did}")),
                                    *lbl,
                                    active,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.hotkey_filter_domain = did;
                                    cx.notify();
                                }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                std_button("hk-recheck", "重新检测冲突", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_domain_for_page("hotkeys", cx);
                                        this.toast_text = Some(("已重新扫描全站快捷键注册与冲突状态".into(), false));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button(
                                    "hk-toggle-excl",
                                    if self.hotkey_exclusions_open { "收起排除应用" } else { "管理排除应用" },
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("shield"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.hotkey_exclusions_open = !this.hotkey_exclusions_open;
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .when(self.hotkey_exclusions_open, |col| {
                col.child(self.render_global_exclusions_card(pal, cx))
            })
            // 7 大业务域热键卡片（1px 扁平分隔行）
            .children(grouped.into_iter().map(|(title, list)| {
                v_flex()
                    .gap(px(7.0))
                    .child(section_heading(format!("{title} ({})", list.len()), pal))
                    .child(
                        elevated_card(pal).overflow_hidden().children(list.into_iter().enumerate().map(|(idx, it)| {
                            let name = it.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                            let sc = it.get("shortcut").and_then(Value::as_str).unwrap_or("").to_string();
                            let conflict = it.get("conflict").and_then(Value::as_bool).unwrap_or(false);
                            let conflict_with = it.get("conflictWith").and_then(Value::as_str).unwrap_or("").to_string();
                            let is_rec = self.recording_hotkey.as_deref() == Some(name.as_str());
                            let name_rec = name.clone();
                            let name_clr = name.clone();

                            h_flex()
                                .w_full()
                                .px(px(16.0))
                                .py(px(10.0))
                                .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .gap(px(1.5))
                                        .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).child(name.clone()))
                                        .when(conflict, |c| {
                                            c.child(
                                                div()
                                                    .text_size(px(11.8))
                                                    .text_color(pal.danger)
                                                    .child(format!("与系统或应用冲突：{conflict_with}")),
                                            )
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(if is_rec {
                                            div()
                                                .id(SharedString::from(format!("hkp-rec-{idx}-{name}")))
                                                .h(px(BTN_H_STANDARD))
                                                .px(px(12.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent)
                                                .flex()
                                                .items_center()
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.cancel_hotkey_recording(cx);
                                                }))
                                                .child(
                                                    div()
                                                        .text_size(px(12.2))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.accent_text)
                                                        .child("按下新组合键... (Esc 取消)"),
                                                )
                                                .into_any_element()
                                        } else {
                                            div()
                                                .id(SharedString::from(format!("hkp-btn-{idx}-{name}")))
                                                .h(px(BTN_H_STANDARD))
                                                .px(px(9.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(if conflict { pal.danger } else { pal.border_subtle })
                                                .hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
                                                .flex()
                                                .items_center()
                                                .cursor_pointer()
                                                .tooltip(|w, cx| Tooltip::new("点击录制新的全局快捷键").build(w, cx))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.begin_hotkey_recording(name_rec.clone(), cx);
                                                }))
                                                .child(kbd_combo(&sc, pal))
                                                .into_any_element()
                                        })
                                        .when(!sc.is_empty() && !is_rec, |r| {
                                            r.child(
                                                icon_button(
                                                    SharedString::from(format!("hkp-clr-{idx}-{name}")),
                                                    "x",
                                                    "清空绑定",
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.apply_hotkey_binding(&name_clr, "", cx);
                                                })),
                                            )
                                        }),
                                )
                        })),
                    )
            }))
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 动作流与超级面板 (workflows)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_workflows_page(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items: Vec<Value> = if !self.workflows_catalog.is_empty() {
            self.workflows_catalog.clone()
        } else {
            fallback_builtin_workflows()
        };

        let input_opts: &[(&str, &str)] = &[
            ("selected_text", "选中文本"),
            ("clipboard", "剪贴板"),
            ("region_capture", "框选截屏"),
            ("smart_auto", "智能上下文"),
        ];
        let step_opts: &[(&str, &str)] = &[
            ("clean_newlines", "去除硬换行"),
            ("trim_text", "修剪空白"),
            ("translate", "双语翻译"),
            ("extract_urls", "提取链接"),
            ("to_uppercase", "转大写"),
            ("base64_encode", "Base64 编码"),
        ];
        let out_opts: &[(&str, &str)] = &[
            ("copy_clipboard", "写入剪贴板"),
            ("replace_inplace", "原位静默替换"),
            ("popup_translate", "悬浮译文窗"),
            ("send_to_todo", "写入 To Do"),
            ("web_search", "网页检索"),
        ];

        v_flex()
            .gap(px(14.0))
            // 极净信息卡（去大方框，唯一主色按钮）
            .child(
                gradient_hero_card(pal).child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(12.0))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(240.0))
                                .gap(px(2.5))
                                .child(div().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).child("多模态动作流引擎 & 上下文超级面板"))
                                .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("自由编排「输入源 -> 清洗/OCR/翻译 -> 原位替换/剪贴板/入待办」，支持快捷键与超级面板一键复用")),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .items_center()
                                .flex_wrap()
                                .child(kbd_combo("Alt+Q", pal))
                                .child(
                                    std_button("wf-open-superpanel", "体验超级面板", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("sparkles"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "superPanel.show",
                                                json!({}),
                                                "已在光标位置唤起上下文超级面板".into(),
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    std_button(
                                        "wf-toggle-create",
                                        if self.wf_create_open { "收起表单" } else { "新建动作流" },
                                        BTN_H_STANDARD,
                                    )
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.wf_create_open = !this.wf_create_open;
                                        cx.notify();
                                    })),
                                ),
                        ),
                ),
            )
            // 内嵌新建自定义动作流表单（中性分段/细描边芯片，零蓝块）
            .when(self.wf_create_open, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("编排新的自定义动作流"))
                        .child(
                            div()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row())
                                .gap(px(10.0))
                                .child(div().flex_1().child(Input::new(&self.wf_name_input).cleanable(true)))
                                .child(div().flex_1().child(Input::new(&self.wf_desc_input).cleanable(true))),
                        )
                        .child(
                            v_flex()
                                .gap(px(8.0))
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(div().w(px(64.0)).text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_muted).child("1. 输入源"))
                                        .child(
                                            segmented_track(pal).children(input_opts.iter().map(|(val, lbl)| {
                                                let active = self.wf_new_input == *val;
                                                segmented_item(
                                                    SharedString::from(format!("wf-in-{val}")),
                                                    *lbl,
                                                    active,
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.wf_new_input = val;
                                                    cx.notify();
                                                }))
                                            })),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(div().w(px(64.0)).text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_muted).child("2. 处理步"))
                                        .children(step_opts.iter().map(|(val, lbl)| {
                                            let active = self.wf_new_step == *val;
                                            selectable_chip(
                                                SharedString::from(format!("wf-st-{val}")),
                                                *lbl,
                                                active,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.wf_new_step = val;
                                                cx.notify();
                                            }))
                                        })),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(div().w(px(64.0)).text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_muted).child("3. 输出端"))
                                        .children(out_opts.iter().map(|(val, lbl)| {
                                            let active = self.wf_new_output == *val;
                                            selectable_chip(
                                                SharedString::from(format!("wf-out-{val}")),
                                                *lbl,
                                                active,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.wf_new_output = val;
                                                cx.notify();
                                            }))
                                        })),
                                ),
                        )
                        .child(
                            h_flex()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    std_button("wf-create-save", "保存动作流", BTN_H_STANDARD)
                                        .outline()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let name = this.wf_name_input.read(cx).value().trim().to_string();
                                            if name.is_empty() {
                                                this.toast_text = Some(("请先填写动作流名称".into(), true));
                                                cx.notify();
                                                return;
                                            }
                                            let desc = this.wf_desc_input.read(cx).value().trim().to_string();
                                            let unix_ms = std::time::SystemTime::now()
                                                .duration_since(std::time::UNIX_EPOCH)
                                                .map(|d| d.as_millis())
                                                .unwrap_or(0);
                                            let wf_id = format!("wf_custom_{unix_ms}");
                                            let payload = json!({
                                                "id": wf_id,
                                                "name": name,
                                                "description": desc,
                                                "enabled": true,
                                                "input": this.wf_new_input,
                                                "steps": [this.wf_new_step],
                                                "output": this.wf_new_output,
                                                "icon": "zap"
                                            });
                                            this.wf_name_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.wf_desc_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.wf_create_open = false;
                                            this.invoke_host_action_and_refresh(
                                                "workflow.save",
                                                payload,
                                                "已创建并保存自定义动作流",
                                                "workflows",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // 动作流单卡扁平列表（1px 细线分隔，零重复盒中套盒）
            .child(section_heading(format!("已注册动作流 ({})", items.len()), pal))
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .children(items.into_iter().enumerate().map(|(idx, wf)| {
                        let id = wf.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let name = wf.get("name").and_then(Value::as_str).unwrap_or("未命名动作流").to_string();
                        let desc = wf.get("description").and_then(Value::as_str).unwrap_or("").to_string();
                        let enabled = wf.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                        let is_builtin = wf.get("builtinPreset").and_then(Value::as_bool).unwrap_or(id.starts_with("preset."));
                        let inp_tok = wf.get("input").or_else(|| wf.get("inputSource")).and_then(Value::as_str).unwrap_or("selected_text");
                        let out_tok = wf.get("output").or_else(|| wf.get("outputAction")).and_then(Value::as_str).unwrap_or("copy_clipboard");

                        let mut chip_steps: Vec<(&'static str, u32)> = vec![(workflow_token_zh(inp_tok), pal.accent_hex)];
                        if let Some(arr) = wf.get("steps").and_then(Value::as_array) {
                            for st in arr.iter().take(3) {
                                if let Some(s) = st.as_str() {
                                    chip_steps.push((workflow_token_zh(s), pal.accent_hex));
                                }
                            }
                        }
                        chip_steps.push((workflow_token_zh(out_tok), pal.accent_hex));

                        let id_run = id.clone();
                        let name_run = name.clone();
                        let wf_for_toggle = wf.clone();
                        let id_del = id.clone();

                        h_flex()
                            .w_full()
                            .px(px(16.0))
                            .py(px(13.0))
                            .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(240.0))
                                    .gap(px(5.0))
                                    .child(
                                        h_flex()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(lucide_svg("zap", 14.0).text_color(pal.text_secondary))
                                            .child(div().text_size(px(13.2)).font_weight(FontWeight::SEMIBOLD).child(name))
                                            .child(
                                                div()
                                                    .px(px(6.5))
                                                    .py(px(1.0))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(if is_builtin { "预设" } else { "自定义" }),
                                            ),
                                    )
                                    .when(!desc.is_empty(), |c| {
                                        c.child(div().text_size(px(12.0)).text_color(pal.text_muted).child(desc))
                                    })
                                    .child(pipeline_flow_chips(&chip_steps, pal)),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        Switch::new(SharedString::from(format!("wf-sw-{idx}")))
                                            .checked(enabled)
                                            .on_change(cx.listener(move |this, next_en, _, cx| {
                                                let mut patched = wf_for_toggle.clone();
                                                if let Some(obj) = patched.as_object_mut() {
                                                    obj.insert("enabled".into(), json!(*next_en));
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "workflow.save",
                                                    patched,
                                                    if *next_en { "已启用动作流" } else { "已停用动作流" },
                                                    "workflows",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button(SharedString::from(format!("wf-run-{idx}")), "运行", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "workflow.execute",
                                                    json!({ "id": id_run }),
                                                    format!("已执行动作流「{name_run}」"),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .when(!is_builtin, |r| {
                                        r.child(
                                            flat_trash_button(
                                                SharedString::from(format!("wf-del-{idx}")),
                                                "删除自定义动作流",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "workflow.delete",
                                                    json!({ "id": id_del }),
                                                    "已删除自定义动作流",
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
    // 5. 按键统计工作台 (stats) — 1:1 复刻原版 KPI + 104/87/60 物理键盘热力图 + 趋势图 + Top 10
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_stats_page(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let agg = self.aggregate_stats_view();
        let all_time_keys = self
            .stats_total
            .get("totalKeystrokes")
            .or_else(|| self.stats_total.get("totalKeys"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .max(agg.period_keys);
        let total_clicks = agg.left_clicks.saturating_add(agg.right_clicks);
        let mouse_meters = agg.mouse_distance_px * (0.0254 / 96.0);
        let total_vk_hits: u64 = agg.vk_counts.values().copied().sum();

        // 合并左右/通用 VK 码构造 Top 10 人类可读排行榜
        let top_keys = build_top_keys_ranking(&agg.vk_counts);
        let max_top_hits = top_keys.first().map(|(_, c)| *c).unwrap_or(1).max(1);
        let top_key_summary = top_keys
            .first()
            .map(|(name, c)| format!("{name} ({})", format_thousands(*c)))
            .unwrap_or_else(|| "暂无记录".to_string());

        let period_kpi_label = match self.stats_range {
            "7d" => "近 7 天敲击",
            "month" => "本月敲击",
            "year" => "本年敲击",
            _ => "今日敲击",
        };

        // 趋势图数据序列与周期汇总
        let trend_points = build_trend_series(&self.stats_history, &self.stats_today, self.stats_range);
        let trend_total: u64 = trend_points.iter().map(|p| p.keys).sum();
        let trend_days: u64 = trend_points.iter().map(|p| p.days_span).sum::<u64>().max(1);
        let trend_avg: u64 = (trend_total + trend_days / 2) / trend_days;
        let trend_peak: u64 = trend_points.iter().map(|p| p.keys).max().unwrap_or(0);
        let trend_title = match self.stats_range {
            "year" => "本年按月敲击趋势",
            "month" => "本月每日敲击趋势",
            _ => "近 7 天敲击趋势",
        };

        v_flex()
            .gap(px(14.0))
            // 1. 顶栏操作：周期分段器（今日 / 近 7 天 / 本月 / 本年）+ 刷新 + 带二次确认清空今日
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        segmented_track(pal).children(
                            [
                                ("today", "今日"),
                                ("7d", "近 7 天"),
                                ("month", "本月"),
                                ("year", "本年"),
                            ]
                            .into_iter()
                            .map(|(rid, lbl)| {
                                let active = self.stats_range == rid;
                                segmented_item(
                                    SharedString::from(format!("stats-rng-{rid}")),
                                    lbl,
                                    active,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.stats_range = rid;
                                    this.stats_clear_confirm = false;
                                    this.fetch_domain_for_page("stats", cx);
                                    cx.notify();
                                }))
                            }),
                        ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                std_button("stats-refresh", "刷新数据", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.stats_clear_confirm = false;
                                        this.fetch_domain_for_page("stats", cx);
                                        this.toast_text = Some(("已刷新按键与鼠标统计数据".into(), false));
                                        cx.notify();
                                    })),
                            )
                            .when(self.stats_clear_confirm, |row| {
                                row.child(
                                    std_button("stats-clear-cancel", "取消", BTN_H_COMPACT)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stats_clear_confirm = false;
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                std_button(
                                    "stats-clear-today",
                                    if self.stats_clear_confirm {
                                        "再点一次确认清空"
                                    } else {
                                        "清空今日"
                                    },
                                    BTN_H_COMPACT,
                                )
                                .when(self.stats_clear_confirm, |b| b.danger())
                                .when(!self.stats_clear_confirm, |b| b.outline())
                                .icon(t3k_btn_icon("trash-2"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.stats_clear_confirm {
                                        this.stats_clear_confirm = true;
                                        this.toast_text = Some((
                                            "二次确认：再点一次将清空今日全部键盘敲击与鼠标统计".into(),
                                            true,
                                        ));
                                        cx.notify();
                                    } else {
                                        this.stats_clear_confirm = false;
                                        this.invoke_host_action_and_refresh(
                                            "stats.clearToday",
                                            json!({}),
                                            "已清空今日敲击与点击统计",
                                            "stats",
                                            cx,
                                        );
                                    }
                                })),
                            ),
                    ),
            )
            // 2. 4 张真实 KPI 概览卡（历史累计 / 当前周期 / 鼠标点击 / 鼠标移动距离）
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(metric_tile(
                        "历史累计敲击",
                        format_thousands(all_time_keys),
                        Some("跨日全量统计总和".to_string()),
                        true,
                        pal,
                    ))
                    .child(metric_tile(
                        period_kpi_label,
                        format_thousands(agg.period_keys),
                        Some(format!("最高频：{top_key_summary}")),
                        false,
                        pal,
                    ))
                    .child(metric_tile(
                        "鼠标点击次数",
                        format_thousands(total_clicks),
                        Some(format!(
                            "左 {} · 右 {}",
                            format_thousands(agg.left_clicks),
                            format_thousands(agg.right_clicks)
                        )),
                        false,
                        pal,
                    ))
                    .child(metric_tile(
                        "鼠标移动距离",
                        format!("{mouse_meters:.1} m"),
                        Some(format!("滚轮 {} 次", format_thousands(agg.scrolls))),
                        false,
                        pal,
                    )),
            )
            // 3. 高保真物理机械键盘热力图（104 全键盘 / 87 TKL / 60 紧凑三规格可切换 + 硬件锁定指示灯）
            .child(self.render_keyboard_heatmap_card(&agg.vk_counts, total_vk_hits, pal, is_narrow, cx))
            // 4. 活动趋势可视化柱状图 + Top 10 高频按键排行（双栏卡片）
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(12.0))
                    // 左栏：活动趋势柱状图
                    .child(
                        elevated_card(pal)
                            .flex_1()
                            .min_w_0()
                            .p(px(16.0))
                            .gap(px(12.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(lucide_svg("chart-column", 14.5).text_color(pal.text_secondary))
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(trend_title),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(format!(
                                                "总计 {} · 日均 {} · 峰值 {}",
                                                format_thousands(trend_total),
                                                format_thousands(trend_avg),
                                                format_thousands(trend_peak),
                                            )),
                                    ),
                            )
                            .child(if trend_points.is_empty() {
                                div()
                                    .h(px(164.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.2))
                                    .text_color(pal.text_muted)
                                    .child("暂无历史趋势样本，日常使用后将自动按日汇总")
                                    .into_any_element()
                            } else {
                                let n = trend_points.len();
                                let label_step = if n <= 12 { 1 } else if n <= 22 { 2 } else { 4 };
                                let max_bar_w = if n <= 7 {
                                    26.0f32
                                } else if n <= 12 {
                                    18.0f32
                                } else {
                                    11.0f32
                                };
                                let bar_gap = if n <= 12 { 6.0f32 } else { 2.5f32 };
                                let max_h = trend_peak.max(1) as f32;

                                v_flex()
                                    .gap(px(6.0))
                                    .child(
                                        h_flex()
                                            .h(px(148.0))
                                            .w_full()
                                            .pt(px(14.0))
                                            .px(px(4.0))
                                            .items_end()
                                            .gap(px(bar_gap))
                                            .border_b_1()
                                            .border_color(pal.divider)
                                            .children(trend_points.iter().enumerate().map(|(idx, pt)| {
                                                let is_peak = trend_peak > 0 && pt.keys == trend_peak;
                                                let bar_h = if pt.keys == 0 {
                                                    3.0f32
                                                } else {
                                                    ((pt.keys as f32 / max_h) * 108.0).max(6.0)
                                                };
                                                let bar_color = if pt.keys == 0 {
                                                    pal.control_track
                                                } else if is_peak {
                                                    pal.accent
                                                } else {
                                                    hex_alpha(pal.accent_hex, if pal.dark { 0xB8 } else { 0x99 })
                                                };
                                                let show_label = idx == 0
                                                    || idx + 1 == n
                                                    || (idx % label_step == 0
                                                        && (n - 1 - idx) >= (label_step / 2).max(1));
                                                let tip = format!(
                                                    "{} · 敲击 {} 次 · 点击 {} 次",
                                                    pt.tooltip_title,
                                                    format_thousands(pt.keys),
                                                    format_thousands(pt.clicks),
                                                );

                                                v_flex()
                                                    .id(SharedString::from(format!("stats-bar-{idx}")))
                                                    .flex_1()
                                                    .min_w(px(5.0))
                                                    .h_full()
                                                    .items_center()
                                                    .justify_end()
                                                    .gap(px(4.0))
                                                    .cursor_pointer()
                                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                                    .when(is_peak && n <= 12, |col| {
                                                        col.child(
                                                            div()
                                                                .text_size(px(10.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.accent_text)
                                                                .child(format_thousands(pt.keys)),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .max_w(px(max_bar_w))
                                                            .h(px(bar_h))
                                                            .rounded(px(3.0))
                                                            .bg(bar_color),
                                                    )
                                                    .child(
                                                        div()
                                                            .h(px(15.0))
                                                            .text_size(px(10.5))
                                                            .text_color(if is_peak {
                                                                pal.text_primary
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(if show_label {
                                                                pt.axis_label.clone()
                                                            } else {
                                                                String::new()
                                                            }),
                                                    )
                                            })),
                                    )
                                    .into_any_element()
                            }),
                    )
                    // 右栏：Top 10 高频按键排行
                    .child(
                        elevated_card(pal)
                            .flex_1()
                            .min_w_0()
                            .p(px(16.0))
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(lucide_svg("keyboard", 14.5).text_color(pal.text_secondary))
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("Top 10 高频按键排行"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(pal.text_muted)
                                            .child(format!("{} 键有记录", agg.vk_counts.values().filter(|&&c| c > 0).count())),
                                    ),
                            )
                            .child(if top_keys.is_empty() {
                                div()
                                    .h(px(164.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.2))
                                    .text_color(pal.text_muted)
                                    .child("暂无按键频次明细")
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .gap(px(7.0))
                                    .children(top_keys.into_iter().take(10).enumerate().map(|(rank, (name, cnt))| {
                                        let bar_ratio = (cnt as f32 / max_top_hits as f32).clamp(0.04, 1.0);
                                        let share_pct = if total_vk_hits > 0 {
                                            (cnt as f64 / total_vk_hits as f64) * 100.0
                                        } else {
                                            0.0
                                        };
                                        let is_top3 = rank < 3;
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .w(px(22.0))
                                                    .text_size(px(11.5))
                                                    .font_weight(if is_top3 {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .text_color(if is_top3 {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_muted
                                                    })
                                                    .child(format!("#{}", rank + 1)),
                                            )
                                            .child(
                                                div()
                                                    .w(px(76.0))
                                                    .flex()
                                                    .items_center()
                                                    .child(kbd_cap(name, pal)),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .h(px(6.0))
                                                    .rounded(px(99.0))
                                                    .bg(pal.control_track)
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .w(gpui_kit::relative(bar_ratio))
                                                            .h_full()
                                                            .rounded(px(99.0))
                                                            .bg(if rank == 0 {
                                                                Hsla::from(rgb(0xEA580C))
                                                            } else if is_top3 {
                                                                pal.accent
                                                            } else {
                                                                hex_alpha(
                                                                    pal.accent_hex,
                                                                    if pal.dark { 0xB8 } else { 0x8F },
                                                                )
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w(px(86.0))
                                                    .text_right()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(format!("{} ({share_pct:.1}%)", format_thousands(cnt))),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    ),
            )
    }

    fn render_keyboard_heatmap_card(
        &self,
        vk_counts: &HashMap<u32, u64>,
        total_vk_hits: u64,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let layout = self.stats_layout;
        let show_f_and_nav = layout != "60";
        let show_numpad = layout == "104";

        // 严格按 840px 画布宽度计算 1u 单元像素，保证 104 / 87 / 60 三规格均 0 裁切、0 溢出
        let (unit_px, gap_px, key_h, cluster_gap, section_gap) = match (layout, is_narrow) {
            ("104", false) => (29.5f32, 2.5f32, 29.0f32, 8.0f32, 7.0f32),
            ("104", true) => (23.0f32, 2.0f32, 24.0f32, 6.0f32, 5.0f32),
            ("87", false) => (34.0f32, 3.0f32, 33.0f32, 10.0f32, 8.0f32),
            ("87", true) => (27.0f32, 2.2f32, 27.0f32, 7.0f32, 6.0f32),
            (_, false) => (38.5f32, 3.5f32, 37.0f32, 0.0f32, 0.0f32),
            (_, true) => (31.0f32, 2.5f32, 30.0f32, 0.0f32, 0.0f32),
        };

        // 遍历全键盘计算最高频键帽用于非线性平方根归一化与峰值角标
        let mut max_hits = 0u64;
        let mut peak_key: Option<(&'static str, &'static str, u64)> = None;
        let mut inspect_spec = |spec: KeyCapSpec| {
            let c: u64 = spec.vks.iter().map(|vk| vk_counts.get(vk).copied().unwrap_or(0)).sum();
            if c > max_hits {
                max_hits = c;
                peak_key = Some((spec.label, spec.full_name, c));
            }
        };
        for item in KB_MAIN_F_ROW {
            if let KbFItem::Key(spec) = *item {
                inspect_spec(spec);
            }
        }
        for row in KB_MAIN_ALPHA_ROWS {
            for spec in *row {
                inspect_spec(*spec);
            }
        }
        for spec in KB_NAV_SYS_ROW {
            inspect_spec(*spec);
        }
        for row in KB_NAV_EDIT_ROWS {
            for spec in *row {
                inspect_spec(*spec);
            }
        }
        for spec in KB_NAV_ARROW_ALL {
            inspect_spec(*spec);
        }
        for spec in KB_NUMPAD_ROW1 {
            inspect_spec(*spec);
        }
        for row in KB_NUMPAD_LEFT_ROWS {
            for spec in *row {
                inspect_spec(*spec);
            }
        }
        inspect_spec(KB_NUMPAD_PLUS);
        inspect_spec(KB_NUMPAD_ENTER);

        let peak_full_name = peak_key.map(|(_, full, _)| full);
        let lock_num = self
            .stats_lock_states
            .get("numLock")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let lock_caps = self
            .stats_lock_states
            .get("capsLock")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let lock_scr = self
            .stats_lock_states
            .get("scrollLock")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let unit_w = move |units: f32| -> f32 { units * unit_px + (units - 1.0) * gap_px };

        let render_cap = |spec: KeyCapSpec, custom_h: f32| -> gpui_kit::AnyElement {
            let count: u64 = spec.vks.iter().map(|vk| vk_counts.get(vk).copied().unwrap_or(0)).sum();
            let pct = if total_vk_hits > 0 {
                (count as f64 / total_vk_hits as f64) * 100.0
            } else {
                0.0
            };
            let is_peak = peak_full_name == Some(spec.full_name) && count > 0;
            let is_locked_on = (spec.full_name == "Caps Lock" && lock_caps)
                || (spec.full_name == "Num Lock" && lock_num)
                || (spec.full_name == "Scroll Lock" && lock_scr);
            let (bg, mut border, fg) = compute_keycap_heat_colors(count, max_hits, pal);
            if is_locked_on {
                border = pal.success;
            }
            let char_len = spec.label.chars().count();
            let label_px = if char_len <= 1 {
                if unit_px >= 32.0 { 11.5 } else { 10.2 }
            } else if char_len == 2 {
                if unit_px >= 32.0 { 10.5 } else { 9.4 }
            } else if spec.units >= 1.5 {
                if unit_px >= 32.0 { 10.5 } else { 9.5 }
            } else if unit_px >= 32.0 {
                9.2
            } else {
                8.2
            };
            let tip = format!(
                "{} · 敲击 {} 次 · 占比 {:.1}%{}{}",
                spec.full_name,
                format_thousands(count),
                pct,
                if is_peak { " · 最高频" } else { "" },
                if is_locked_on { " · 硬件锁定开启" } else { "" },
            );

            div()
                .id(SharedString::from(format!("kb-cap-{}", spec.full_name)))
                .relative()
                .w(px(unit_w(spec.units)))
                .h(px(custom_h))
                .rounded(px(R_CHIP))
                .bg(bg)
                .border_1()
                .border_color(border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .when(is_peak, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(2.5))
                            .right(px(2.5))
                            .size(px(4.5))
                            .rounded(px(99.0))
                            .bg(rgb(0xFEF08A)),
                    )
                })
                .when(!is_peak && is_locked_on, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(2.5))
                            .right(px(2.5))
                            .size(px(4.5))
                            .rounded(px(99.0))
                            .bg(pal.success),
                    )
                })
                .child(
                    div()
                        .text_size(px(label_px))
                        .font_weight(if count > 0 { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                        .text_color(fg)
                        .child(spec.label),
                )
                .into_any_element()
        };

        let layout_subtitle = match layout {
            "87" => "87 键紧凑 TKL",
            "60" => "60 键极简布局",
            _ => "104 键全尺寸键盘",
        };
        let tall_h = key_h * 2.0 + gap_px;

        // 连续热力图例色块（静谧微灰 -> 清雅天蓝 -> 浓郁信号蓝 -> 琥珀金 -> 炽热琥珀橙）
        let legend_swatches: [Hsla; 5] = [
            pal.kbd_bg,
            hex_alpha(0x38BDF8, if pal.dark { 0x60 } else { 0x58 }),
            hex_alpha(if pal.dark { 0x3B82F6 } else { 0x2563EB }, 0xC4),
            hex_alpha(0xF59E0B, 0xD8),
            Hsla::from(rgb(0xEA580C)),
        ];

        elevated_card(pal)
            .p(px(14.0))
            .gap(px(12.0))
            // 顶部标题与 104 / 87 / 60 规格切换器
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("keyboard", 15.0).text_color(pal.text_secondary))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("物理机械键盘热力图 · {layout_subtitle}")),
                            ),
                    )
                    .child(
                        segmented_track(pal).children(
                            [("104", "104 全键盘"), ("87", "87 TKL"), ("60", "60 紧凑")]
                                .into_iter()
                                .map(|(lid, lbl)| {
                                    let active = self.stats_layout == lid;
                                    segmented_item(
                                        SharedString::from(format!("stats-kb-lay-{lid}")),
                                        lbl,
                                        active,
                                        24.0,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.stats_layout = lid;
                                        cx.notify();
                                    }))
                                }),
                        ),
                    ),
            )
            // 物理盘体框架（居中展示）
            .child(
                div().w_full().flex().justify_center().child(
                    h_flex()
                        .p(px(10.0))
                        .rounded(px(R_CARD))
                        .bg(if pal.dark { rgb(0x141518) } else { rgb(0xEFEFF1) })
                        .border_1()
                        .border_color(pal.border_hairline)
                        .gap(px(cluster_gap))
                        .items_start()
                        // 区块 1：主键区 (15u)
                        .child(
                            v_flex()
                                .gap(px(gap_px))
                                .when(show_f_and_nav, |col| {
                                    col.child(
                                        h_flex()
                                            .gap(px(gap_px))
                                            .items_center()
                                            .children(KB_MAIN_F_ROW.iter().map(|item| match *item {
                                                KbFItem::Key(spec) => render_cap(spec, key_h),
                                                KbFItem::Gap(u) => {
                                                    div().w(px(unit_w(u))).h(px(key_h)).into_any_element()
                                                }
                                            })),
                                    )
                                    .child(div().h(px(section_gap)))
                                })
                                .children(KB_MAIN_ALPHA_ROWS.iter().map(|row| {
                                    h_flex()
                                        .gap(px(gap_px))
                                        .items_center()
                                        .children(row.iter().map(|spec| render_cap(*spec, key_h)))
                                })),
                        )
                        // 区块 2：编辑与方向键区 (3u，87 TKL 与 104 全键盘可见)
                        .when(show_f_and_nav, |chassis| {
                            chassis.child(
                                v_flex()
                                    .gap(px(gap_px))
                                    // 顶行系统键：Prt / Scr / Pau
                                    .child(
                                        h_flex()
                                            .gap(px(gap_px))
                                            .children(KB_NAV_SYS_ROW.iter().map(|spec| render_cap(*spec, key_h))),
                                    )
                                    .child(div().h(px(section_gap)))
                                    // 编辑键 2 行
                                    .children(KB_NAV_EDIT_ROWS.iter().map(|row| {
                                        h_flex()
                                            .gap(px(gap_px))
                                            .children(row.iter().map(|spec| render_cap(*spec, key_h)))
                                    }))
                                    // 中间空行（与主区第 3 行齐平）
                                    .child(div().h(px(key_h)))
                                    // 倒 T 方向键上排（空 + ↑ + 空）
                                    .child(
                                        h_flex()
                                            .gap(px(gap_px))
                                            .child(div().w(px(unit_px)).h(px(key_h)))
                                            .child(render_cap(KB_NAV_ARROW_UP, key_h))
                                            .child(div().w(px(unit_px)).h(px(key_h))),
                                    )
                                    // 倒 T 方向键下排（← ↓ →）
                                    .child(
                                        h_flex()
                                            .gap(px(gap_px))
                                            .child(render_cap(KB_NAV_ARROW_LEFT, key_h))
                                            .child(render_cap(KB_NAV_ARROW_DOWN, key_h))
                                            .child(render_cap(KB_NAV_ARROW_RIGHT, key_h)),
                                    ),
                            )
                        })
                        // 区块 3：数字小键盘区 (4u，仅 104 全键盘可见，顶部配实时 NUM / CAPS / SCR 硬件指示灯)
                        .when(show_numpad, |chassis| {
                            let led_badge = |lbl: &'static str, on: bool| {
                                h_flex()
                                    .gap(px(3.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(5.5))
                                            .rounded(px(99.0))
                                            .bg(if on { pal.success } else { pal.border_strong }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(8.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if on { pal.text_primary } else { pal.text_muted })
                                            .child(lbl),
                                    )
                            };

                            chassis.child(
                                v_flex()
                                    .gap(px(gap_px))
                                    // 硬件锁定指示灯面板（高度与 F 行严格对齐）
                                    .child(
                                        h_flex()
                                            .w(px(unit_w(4.0)))
                                            .h(px(key_h))
                                            .px(px(6.0))
                                            .rounded(px(R_CHIP))
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .justify_between()
                                            .child(led_badge("NUM", lock_num))
                                            .child(led_badge("CAPS", lock_caps))
                                            .child(led_badge("SCR", lock_scr)),
                                    )
                                    .child(div().h(px(section_gap)))
                                    // 小键盘第 1 行：Num / * -
                                    .child(
                                        h_flex()
                                            .gap(px(gap_px))
                                            .children(KB_NUMPAD_ROW1.iter().map(|spec| render_cap(*spec, key_h))),
                                    )
                                    // 小键盘第 2~5 行：左 3 列常规键 + 右 1 列 2u 竖长 + / NumEnter
                                    .child(
                                        h_flex()
                                            .gap(px(gap_px))
                                            .items_start()
                                            .child(
                                                v_flex()
                                                    .gap(px(gap_px))
                                                    .children(KB_NUMPAD_LEFT_ROWS.iter().map(|row| {
                                                        h_flex()
                                                            .gap(px(gap_px))
                                                            .children(row.iter().map(|spec| render_cap(*spec, key_h)))
                                                    })),
                                            )
                                            .child(
                                                v_flex()
                                                    .gap(px(gap_px))
                                                    .child(render_cap(KB_NUMPAD_PLUS, tall_h))
                                                    .child(render_cap(KB_NUMPAD_ENTER, tall_h)),
                                            ),
                                    ),
                            )
                        }),
                ),
            )
            // 底部热力色阶图例 + 最高频按键摘要
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(div().text_size(px(11.5)).text_color(pal.text_muted).child("热力色阶：空闲"))
                            .child(
                                h_flex()
                                    .gap(px(2.5))
                                    .items_center()
                                    .children(legend_swatches.into_iter().map(|col| {
                                        div()
                                            .w(px(16.0))
                                            .h(px(7.0))
                                            .rounded(px(2.0))
                                            .bg(col)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                    })),
                            )
                            .child(div().text_size(px(11.5)).text_color(pal.text_muted).child("高频峰值")),
                    )
                    .child(if let Some((_, full_name, cnt)) = peak_key {
                        let pct = if total_vk_hits > 0 {
                            (cnt as f64 / total_vk_hits as f64) * 100.0
                        } else {
                            0.0
                        };
                        h_flex()
                            .px(px(9.0))
                            .py(px(3.0))
                            .rounded(px(R_CHIP))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(6.0))
                            .items_center()
                            .child(div().size(px(6.0)).rounded(px(99.0)).bg(rgb(0xEA580C)))
                            .child(
                                div()
                                    .text_size(px(11.8))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(format!(
                                        "最高频按键：{full_name} · {} 次 · {pct:.1}%",
                                        format_thousands(cnt),
                                    )),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .text_size(px(11.8))
                            .text_color(pal.text_muted)
                            .child("当前周期暂无按键记录，悬停任意键帽可查看明细")
                            .into_any_element()
                    }),
            )
    }

    fn aggregate_stats_view(&self) -> StatsAggregate {
        let mut agg = StatsAggregate::default();
        match self.stats_range {
            "today" => {
                accumulate_day_stats(&self.stats_today, &mut agg);
                // 若今日接口尚未回包但历史表末尾已有今日数据，做无损兜底
                if agg.period_keys == 0 && agg.left_clicks == 0 && agg.right_clicks == 0 {
                    if let Some(last) = self.stats_history.last() {
                        accumulate_day_stats(last, &mut agg);
                    }
                }
            }
            "7d" => {
                let start = self.stats_history.len().saturating_sub(7);
                for day in &self.stats_history[start..] {
                    accumulate_day_stats(day, &mut agg);
                }
                if self.stats_history.is_empty() {
                    accumulate_day_stats(&self.stats_today, &mut agg);
                }
            }
            "month" => {
                let ym_prefix = self
                    .stats_history
                    .last()
                    .and_then(|d| d.get("date").and_then(Value::as_str))
                    .and_then(|s| s.get(..7))
                    .unwrap_or("");
                let mut matched = 0usize;
                for day in &self.stats_history {
                    let dstr = day.get("date").and_then(Value::as_str).unwrap_or("");
                    if ym_prefix.is_empty() || dstr.starts_with(ym_prefix) {
                        accumulate_day_stats(day, &mut agg);
                        matched += 1;
                    }
                }
                if matched == 0 {
                    accumulate_day_stats(&self.stats_today, &mut agg);
                }
            }
            "year" => {
                let y_prefix = self
                    .stats_history
                    .last()
                    .and_then(|d| d.get("date").and_then(Value::as_str))
                    .and_then(|s| s.get(..4))
                    .unwrap_or("");
                let mut matched = 0usize;
                for day in &self.stats_history {
                    let dstr = day.get("date").and_then(Value::as_str).unwrap_or("");
                    if y_prefix.is_empty() || dstr.starts_with(y_prefix) {
                        accumulate_day_stats(day, &mut agg);
                        matched += 1;
                    }
                }
                if matched == 0 {
                    accumulate_day_stats(&self.stats_today, &mut agg);
                }
            }
            _ => {
                for day in &self.stats_history {
                    accumulate_day_stats(day, &mut agg);
                }
            }
        }
        agg
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 6. 性能与内存治理工作台 (performance)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_performance_page(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hw = self.perf_profile.get("hardware");
        let budgets = self.perf_profile.get("budgets");

        let mem_tier = hw.and_then(|h| h.get("memoryTier")).and_then(Value::as_str).unwrap_or("standard");
        let total_gb = hw.and_then(|h| h.get("totalMemoryGB")).and_then(Value::as_f64).unwrap_or(0.0);
        let storage = hw.and_then(|h| h.get("storageType")).and_then(Value::as_str).unwrap_or("ssd");
        let os_gen = hw.and_then(|h| h.get("osGeneration")).and_then(Value::as_str).unwrap_or("win11");
        let gpu_cls = hw.and_then(|h| h.get("gpuClass")).and_then(Value::as_str).unwrap_or("integrated");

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

        let policy_rows: Vec<(&str, String)> = vec![
            ("贴图热像素预算", format!("{} MB", budgets.and_then(|b| b.get("pinHotPixelBudgetMB")).and_then(Value::as_u64).unwrap_or(96))),
            ("截图历史内存上限", format!("{} MB", budgets.and_then(|b| b.get("captureHistoryMaxMemoryMB")).and_then(Value::as_u64).unwrap_or(64))),
            ("OCR 进程闲置退出", format!("{} 秒", budgets.and_then(|b| b.get("ocrWorkerIdleExitSec")).and_then(Value::as_u64).unwrap_or(180))),
            ("剪贴板闲置销毁", format!("{} 分钟", budgets.and_then(|b| b.get("clipboardIdleDestroyMin")).and_then(Value::as_u64).unwrap_or(15))),
            ("设置窗口闲置回收", format!("{} 分钟", budgets.and_then(|b| b.get("settingsIdleDestroyMin")).and_then(Value::as_u64).unwrap_or(5))),
            ("搜索窗闲置释放", format!("{} 分钟", budgets.and_then(|b| b.get("searchIdleDestroyMin")).and_then(Value::as_u64).unwrap_or(10))),
            ("空闲私有工作集水位", format!("{} MB", budgets.and_then(|b| b.get("idlePrivateWsWatermarkMB")).and_then(Value::as_u64).unwrap_or(64))),
            ("HDD 页面文件防抖护栏", if budgets.and_then(|b| b.get("hddPagefileGuardActive")).and_then(Value::as_bool).unwrap_or(false) { "已激活".into() } else { "SSD 直通".into() }),
        ];

        v_flex()
            .gap(px(16.0))
            // 4 张硬件与进程画像卡
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(12.0))
                    .child(metric_tile(
                        "主引擎物理工作集",
                        if host_ws > 0.0 { format!("{host_ws:.1} MB") } else { "待联机采样".into() },
                        Some(format!("CPU 瞬时 {:.1}%", cpu_pct)),
                        true,
                        pal,
                    ))
                    .child(metric_tile(
                        "GPUI 原生界面宿主",
                        format!("{gpui_ws:.1} MB"),
                        Some(if self.diag.warp_env_hint_applied { "WARP 兼容渲染".into() } else { "D3D11 硬件合成".into() }),
                        false,
                        pal,
                    ))
                    .child(metric_tile(
                        "本机硬件内存档位",
                        mem_tier.to_ascii_uppercase(),
                        Some(if total_gb > 0.0 { format!("物理内存 {:.0} GB", total_gb) } else { "自动自适应".into() }),
                        false,
                        pal,
                    ))
                    .child(metric_tile(
                        "存储介质与图形级别",
                        format!("{} · {}", storage.to_ascii_uppercase(), os_gen.to_ascii_uppercase()),
                        Some(format!("GPU: {} ({gpu_cls})", self.diag.gpu.primary_adapter_name)),
                        false,
                        pal,
                    )),
            )
            // 一键释放内存控制卡（去大方框，唯一主色按钮）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("冷路径物理内存主动修剪"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("立即将闲置渲染缓冲与历史工作集归还给 Windows 内存管理器，不影响正在监听的服务")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(
                                        std_button("perf-refresh", "刷新采样", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("refresh-cw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fetch_domain_for_page("performance", cx);
                                            })),
                                    )
                                    .child(
                                        std_button("perf-trim-now", "立即释放闲置内存", BTN_H_STANDARD)
                                            .primary()
                                            .icon(t3k_btn_icon("zap"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "perf.trimMemory",
                                                    json!({}),
                                                    "已完成工作集物理内存收缩并刷新实时指标",
                                                    "performance",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            )
            // 跨硬件自适应资源治理策略清单（1px 扁平分隔行）
            .child(section_heading("跨硬件自适应资源治理策略（实时生效）", pal))
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .children(policy_rows.into_iter().enumerate().map(|(i, (k, v))| {
                        h_flex()
                            .w_full()
                            .px(px(16.0))
                            .py(px(10.0))
                            .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).child(k))
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(R_CHIP))
                                    .bg(pal.control_track)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(v),
                            )
                    })),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 7. 关于与更新工作台 (about)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_about_page(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ver = self
            .system_info
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("1.7.0")
            .to_string();
        let build_date = self
            .system_info
            .get("buildDate")
            .and_then(Value::as_str)
            .unwrap_or("2026")
            .to_string();
        let arch = self
            .system_info
            .get("cpuArch")
            .and_then(Value::as_str)
            .unwrap_or("x64")
            .to_string();

        let upd_status = self
            .update_state
            .get("status")
            .or_else(|| self.update_state.get("state"))
            .and_then(Value::as_str)
            .unwrap_or("idle");
        let latest_ver = self
            .update_state
            .get("latestVersion")
            .or_else(|| self.update_state.get("version"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let has_update = self
            .update_state
            .get("hasUpdate")
            .or_else(|| self.update_state.get("updateAvailable"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ready_install = upd_status == "downloaded" || upd_status == "ready";

        let ping_preview = if self.privacy_ping_preview.is_object() && !self.privacy_ping_preview.as_object().map(|m| m.is_empty()).unwrap_or(true) {
            serde_json::to_string_pretty(&self.privacy_ping_preview).unwrap_or_default()
        } else {
            format!(r#"{{ "version": "{ver}", "arch": "{arch}", "channel": "stable", "deviceId": null }}"#)
        };

        v_flex()
            .gap(px(14.0))
            // 品牌信息卡（精致品牌标 + 中性版本微标签）
            .child(
                gradient_hero_card(pal).child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(14.0))
                        .child(
                            h_flex()
                                .gap(px(12.0))
                                .items_center()
                                .child(brand_logo_badge(pal, "T", 36.0))
                                .child(
                                    v_flex()
                                        .gap(px(3.0))
                                        .child(
                                            h_flex()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).child("Tools3000"))
                                                .child(
                                                    div()
                                                        .px(px(7.5))
                                                        .py(px(1.5))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.control_track)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .text_size(px(11.8))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(format!("v{ver}")),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.2))
                                                .text_color(pal.text_muted)
                                                .child(format!("原生 Windows 桌面效率套件 · {arch} · 构建 {build_date} · GPUI 0.3.0")),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .flex_wrap()
                                .child(
                                    std_button("about-whatsnew", "查看更新日志", BTN_H_STANDARD)
                                        .outline()
                                        .icon(t3k_btn_icon("file-text"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.active_modal = Some(ActiveModal::WhatsNew);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button("about-check-upd", "检查更新", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "app.checkForUpdates",
                                                json!({}),
                                                "已向官方发布通道发起版本更新检测",
                                                "about",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                ),
            )
            // 更新状态卡片
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(if has_update {
                                        pulsing_status_pill("about-upd-dot", pal.accent, format!("发现新版本 v{latest_ver}"), pal)
                                    } else {
                                        status_pill(pal.success, "当前已是最新版本", pal)
                                    })
                                    .child(div().text_size(px(12.2)).text_color(pal.text_muted).child(format!("通道状态：{upd_status}"))),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .when(has_update && !ready_install, |r| {
                                        r.child(
                                            std_button("about-dl-upd", "下载更新包", BTN_H_STANDARD)
                                                .outline()
                                                .icon(t3k_btn_icon("download"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "app.downloadUpdate",
                                                        json!({}),
                                                        "已开始后台下载官方签名安装包",
                                                        "about",
                                                        cx,
                                                    );
                                                })),
                                        )
                                    })
                                    .when(ready_install, |r| {
                                        r.child(
                                            std_button("about-inst-upd", "立即安装并重启", BTN_H_STANDARD)
                                                .outline()
                                                .icon(t3k_btn_icon("power"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "app.installUpdate",
                                                        json!({}),
                                                        "正在拉起官方安装程序完成就地升级...".into(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                    }),
                            ),
                    ),
            )
            // 隐私透明与心跳预览卡片
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("隐私安全零采集声明与心跳载荷透明预览"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("Tools3000 绝不上传剪贴板、截图、文件名或硬件指纹；匿名版本心跳仅含版本号与架构")),
                    )
                    .child(
                        div()
                            .p(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.control_track)
                            .text_size(px(12.0))
                            .text_color(pal.text_secondary)
                            .child(ping_preview),
                    ),
            )
            // GPL-3.0 开源协议与作者署名
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(3.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("开源许可与法定版权声明"))
                            .child(div().text_size(px(12.5)).text_color(pal.text_primary).child("Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("本软件依据 GNU General Public License v3.0 (GPL-3.0) 开源协议发布，作者署名：Yy1 (@yuan278501381)。")),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("about-gh-repo", "GitHub 官方仓库", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.openExternal",
                                            json!({ "url": "https://github.com/yuan278501381/tools3000" }),
                                            "已打开 Tools3000 GitHub 官方仓库".into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("about-gh-author", "作者主页 (@yuan278501381)", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("globe"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.openExternal",
                                            json!({ "url": "https://github.com/yuan278501381" }),
                                            "已打开作者 GitHub 主页".into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("about-open-fb", "提交问题反馈", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("message-square-plus"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.feedback_result = None;
                                        this.active_modal = Some(ActiveModal::Feedback);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// 按键统计纯数据建模、104/87/60 物理机械键盘矩阵与 Windows VK 码映射表
// ═════════════════════════════════════════════════════════════════════════════

#[derive(Default)]
struct StatsAggregate {
    period_keys: u64,
    left_clicks: u64,
    right_clicks: u64,
    mouse_distance_px: f64,
    scrolls: u64,
    vk_counts: HashMap<u32, u64>,
}

struct TrendBarPoint {
    axis_label: String,
    tooltip_title: String,
    keys: u64,
    clicks: u64,
    days_span: u64,
}

#[derive(Clone, Copy)]
struct KeyCapSpec {
    label: &'static str,
    full_name: &'static str,
    vks: &'static [u32],
    units: f32,
}

#[derive(Clone, Copy)]
enum KbFItem {
    Key(KeyCapSpec),
    Gap(f32),
}

const fn kcap(label: &'static str, full_name: &'static str, vks: &'static [u32], units: f32) -> KeyCapSpec {
    KeyCapSpec { label, full_name, vks, units }
}

const KB_MAIN_F_ROW: &[KbFItem] = &[
    KbFItem::Key(kcap("Esc", "Escape", &[0x1B], 1.0)),
    KbFItem::Gap(1.0),
    KbFItem::Key(kcap("F1", "F1", &[0x70], 1.0)),
    KbFItem::Key(kcap("F2", "F2", &[0x71], 1.0)),
    KbFItem::Key(kcap("F3", "F3", &[0x72], 1.0)),
    KbFItem::Key(kcap("F4", "F4", &[0x73], 1.0)),
    KbFItem::Gap(0.5),
    KbFItem::Key(kcap("F5", "F5", &[0x74], 1.0)),
    KbFItem::Key(kcap("F6", "F6", &[0x75], 1.0)),
    KbFItem::Key(kcap("F7", "F7", &[0x76], 1.0)),
    KbFItem::Key(kcap("F8", "F8", &[0x77], 1.0)),
    KbFItem::Gap(0.5),
    KbFItem::Key(kcap("F9", "F9", &[0x78], 1.0)),
    KbFItem::Key(kcap("F10", "F10", &[0x79], 1.0)),
    KbFItem::Key(kcap("F11", "F11", &[0x7A], 1.0)),
    KbFItem::Key(kcap("F12", "F12", &[0x7B], 1.0)),
];

const KB_MAIN_ALPHA_ROWS: &[&[KeyCapSpec]] = &[
    // 数字行 (15u)
    &[
        kcap("`", "Backquote", &[0xC0], 1.0),
        kcap("1", "1", &[0x31], 1.0),
        kcap("2", "2", &[0x32], 1.0),
        kcap("3", "3", &[0x33], 1.0),
        kcap("4", "4", &[0x34], 1.0),
        kcap("5", "5", &[0x35], 1.0),
        kcap("6", "6", &[0x36], 1.0),
        kcap("7", "7", &[0x37], 1.0),
        kcap("8", "8", &[0x38], 1.0),
        kcap("9", "9", &[0x39], 1.0),
        kcap("0", "0", &[0x30], 1.0),
        kcap("-", "Minus", &[0xBD], 1.0),
        kcap("=", "Equals", &[0xBB], 1.0),
        kcap("Bksp", "Backspace", &[0x08], 2.0),
    ],
    // QWERTY 行 (15u)
    &[
        kcap("Tab", "Tab", &[0x09], 1.5),
        kcap("Q", "Q", &[0x51], 1.0),
        kcap("W", "W", &[0x57], 1.0),
        kcap("E", "E", &[0x45], 1.0),
        kcap("R", "R", &[0x52], 1.0),
        kcap("T", "T", &[0x54], 1.0),
        kcap("Y", "Y", &[0x59], 1.0),
        kcap("U", "U", &[0x55], 1.0),
        kcap("I", "I", &[0x49], 1.0),
        kcap("O", "O", &[0x4F], 1.0),
        kcap("P", "P", &[0x50], 1.0),
        kcap("[", "Left Bracket", &[0xDB], 1.0),
        kcap("]", "Right Bracket", &[0xDD], 1.0),
        kcap("\\", "Backslash", &[0xDC], 1.5),
    ],
    // ASDF 行 (15u)
    &[
        kcap("Caps", "Caps Lock", &[0x14], 1.75),
        kcap("A", "A", &[0x41], 1.0),
        kcap("S", "S", &[0x53], 1.0),
        kcap("D", "D", &[0x44], 1.0),
        kcap("F", "F", &[0x46], 1.0),
        kcap("G", "G", &[0x47], 1.0),
        kcap("H", "H", &[0x48], 1.0),
        kcap("J", "J", &[0x4A], 1.0),
        kcap("K", "K", &[0x4B], 1.0),
        kcap("L", "L", &[0x4C], 1.0),
        kcap(";", "Semicolon", &[0xBA], 1.0),
        kcap("'", "Quote", &[0xDE], 1.0),
        kcap("Enter", "Enter", &[0x0D], 2.25),
    ],
    // ZXCV 行 (15u)
    &[
        kcap("Shift", "Left Shift", &[0xA0, 0x10], 2.25),
        kcap("Z", "Z", &[0x5A], 1.0),
        kcap("X", "X", &[0x58], 1.0),
        kcap("C", "C", &[0x43], 1.0),
        kcap("V", "V", &[0x56], 1.0),
        kcap("B", "B", &[0x42], 1.0),
        kcap("N", "N", &[0x4E], 1.0),
        kcap("M", "M", &[0x4D], 1.0),
        kcap(",", "Comma", &[0xBC], 1.0),
        kcap(".", "Period", &[0xBE], 1.0),
        kcap("/", "Slash", &[0xBF], 1.0),
        kcap("Shift", "Right Shift", &[0xA1], 2.75),
    ],
    // 底层修饰与空格行 (15u)
    &[
        kcap("Ctrl", "Left Ctrl", &[0xA2, 0x11], 1.25),
        kcap("Win", "Left Win", &[0x5B], 1.25),
        kcap("Alt", "Left Alt", &[0xA4, 0x12], 1.25),
        kcap("Space", "Space", &[0x20], 6.25),
        kcap("Alt", "Right Alt", &[0xA5], 1.25),
        kcap("Win", "Right Win", &[0x5C], 1.25),
        kcap("Menu", "Menu", &[0x5D], 1.25),
        kcap("Ctrl", "Right Ctrl", &[0xA3], 1.25),
    ],
];

const KB_NAV_SYS_ROW: &[KeyCapSpec] = &[
    kcap("Prt", "Print Screen", &[0x2C], 1.0),
    kcap("Scr", "Scroll Lock", &[0x91], 1.0),
    kcap("Pau", "Pause", &[0x13], 1.0),
];

const KB_NAV_EDIT_ROWS: &[&[KeyCapSpec]] = &[
    &[
        kcap("Ins", "Insert", &[0x2D], 1.0),
        kcap("Home", "Home", &[0x24], 1.0),
        kcap("PgUp", "Page Up", &[0x21], 1.0),
    ],
    &[
        kcap("Del", "Delete", &[0x2E], 1.0),
        kcap("End", "End", &[0x23], 1.0),
        kcap("PgDn", "Page Down", &[0x22], 1.0),
    ],
];

const KB_NAV_ARROW_UP: KeyCapSpec = kcap("↑", "Up Arrow", &[0x26], 1.0);
const KB_NAV_ARROW_LEFT: KeyCapSpec = kcap("←", "Left Arrow", &[0x25], 1.0);
const KB_NAV_ARROW_DOWN: KeyCapSpec = kcap("↓", "Down Arrow", &[0x28], 1.0);
const KB_NAV_ARROW_RIGHT: KeyCapSpec = kcap("→", "Right Arrow", &[0x27], 1.0);

const KB_NAV_ARROW_ALL: &[KeyCapSpec] = &[
    KB_NAV_ARROW_UP,
    KB_NAV_ARROW_LEFT,
    KB_NAV_ARROW_DOWN,
    KB_NAV_ARROW_RIGHT,
];

const KB_NUMPAD_ROW1: &[KeyCapSpec] = &[
    kcap("Num", "Num Lock", &[0x90], 1.0),
    kcap("/", "Numpad /", &[0x6F], 1.0),
    kcap("*", "Numpad *", &[0x6A], 1.0),
    kcap("-", "Numpad -", &[0x6D], 1.0),
];

const KB_NUMPAD_LEFT_ROWS: &[&[KeyCapSpec]] = &[
    &[
        kcap("7", "Numpad 7", &[0x67], 1.0),
        kcap("8", "Numpad 8", &[0x68], 1.0),
        kcap("9", "Numpad 9", &[0x69], 1.0),
    ],
    &[
        kcap("4", "Numpad 4", &[0x64], 1.0),
        kcap("5", "Numpad 5", &[0x65], 1.0),
        kcap("6", "Numpad 6", &[0x66], 1.0),
    ],
    &[
        kcap("1", "Numpad 1", &[0x61], 1.0),
        kcap("2", "Numpad 2", &[0x62], 1.0),
        kcap("3", "Numpad 3", &[0x63], 1.0),
    ],
    &[
        kcap("0", "Numpad 0", &[0x60], 2.0),
        kcap(".", "Numpad .", &[0x6E], 1.0),
    ],
];

const KB_NUMPAD_PLUS: KeyCapSpec = kcap("+", "Numpad +", &[0x6B], 1.0);
const KB_NUMPAD_ENTER: KeyCapSpec = kcap("Ent", "Numpad Enter", &[0x10D], 1.0);

fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let len = bytes.len();
    if len <= 3 {
        return s;
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

fn accumulate_day_stats(v: &Value, dst: &mut StatsAggregate) {
    dst.period_keys = dst.period_keys.saturating_add(
        v.get("totalKeys")
            .or_else(|| v.get("keyCount"))
            .or_else(|| v.get("totalKeystrokes"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
    );
    dst.left_clicks = dst
        .left_clicks
        .saturating_add(v.get("leftClicks").and_then(Value::as_u64).unwrap_or(0));
    dst.right_clicks = dst
        .right_clicks
        .saturating_add(v.get("rightClicks").and_then(Value::as_u64).unwrap_or(0));
    dst.mouse_distance_px += v
        .get("mouseDistance")
        .and_then(Value::as_f64)
        .filter(|d| d.is_finite() && *d >= 0.0)
        .unwrap_or(0.0);
    dst.scrolls = dst
        .scrolls
        .saturating_add(v.get("scrolls").and_then(Value::as_u64).unwrap_or(0));

    if let Some(obj) = v
        .get("keyMap")
        .or_else(|| v.get("keyCounts"))
        .and_then(Value::as_object)
    {
        for (k, c) in obj {
            if let (Ok(vk), Some(cnt)) = (k.parse::<u32>(), c.as_u64()) {
                if cnt > 0 && vk <= 511 {
                    let entry = dst.vk_counts.entry(vk).or_insert(0);
                    *entry = entry.saturating_add(cnt);
                }
            }
        }
    }
}

fn build_trend_series(history: &[Value], today: &Value, range: &str) -> Vec<TrendBarPoint> {
    if history.is_empty() {
        let tk = today.get("totalKeys").and_then(Value::as_u64).unwrap_or(0);
        let lc = today.get("leftClicks").and_then(Value::as_u64).unwrap_or(0);
        let rc = today.get("rightClicks").and_then(Value::as_u64).unwrap_or(0);
        if tk > 0 || lc > 0 || rc > 0 {
            return vec![TrendBarPoint {
                axis_label: "今日".to_string(),
                tooltip_title: "今日实时统计".to_string(),
                keys: tk,
                clicks: lc.saturating_add(rc),
                days_span: 1,
            }];
        }
        return Vec::new();
    }

    let read_pair = |day: &Value| -> (u64, u64) {
        let k = day
            .get("totalKeys")
            .or_else(|| day.get("keyCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let c = day.get("leftClicks").and_then(Value::as_u64).unwrap_or(0)
            + day.get("rightClicks").and_then(Value::as_u64).unwrap_or(0);
        (k, c)
    };

    if range == "year" {
        let cur_year = history
            .last()
            .and_then(|d| d.get("date").and_then(Value::as_str))
            .and_then(|s| s.get(..4))
            .unwrap_or("");
        let mut by_month: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
        for day in history {
            let dstr = day.get("date").and_then(Value::as_str).unwrap_or("");
            if !cur_year.is_empty() && !dstr.starts_with(cur_year) {
                continue;
            }
            if let Some(ym) = dstr.get(..7) {
                let (k, c) = read_pair(day);
                let slot = by_month.entry(ym.to_string()).or_insert((0, 0, 0));
                slot.0 = slot.0.saturating_add(k);
                slot.1 = slot.1.saturating_add(c);
                slot.2 = slot.2.saturating_add(1);
            }
        }
        return by_month
            .into_iter()
            .map(|(ym, (k, c, span))| {
                let m_num = ym.get(5..7).and_then(|s| s.parse::<u32>().ok()).unwrap_or(1);
                TrendBarPoint {
                    axis_label: format!("{m_num}月"),
                    tooltip_title: format!("{ym} ({span} 天)"),
                    keys: k,
                    clicks: c,
                    days_span: span.max(1),
                }
            })
            .collect();
    }

    if range == "month" {
        let cur_ym = history
            .last()
            .and_then(|d| d.get("date").and_then(Value::as_str))
            .and_then(|s| s.get(..7))
            .unwrap_or("");
        let filtered: Vec<&Value> = history
            .iter()
            .filter(|d| {
                let dstr = d.get("date").and_then(Value::as_str).unwrap_or("");
                cur_ym.is_empty() || dstr.starts_with(cur_ym)
            })
            .collect();
        let slice = if filtered.is_empty() {
            let start = history.len().saturating_sub(31);
            history[start..].iter().collect()
        } else {
            filtered
        };
        return slice
            .into_iter()
            .map(|day| {
                let dstr = day.get("date").and_then(Value::as_str).unwrap_or("");
                let (k, c) = read_pair(day);
                let day_label = dstr
                    .get(8..10)
                    .map(|s| s.trim_start_matches('0').to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| dstr.get(5..).unwrap_or(dstr).to_string());
                TrendBarPoint {
                    axis_label: day_label,
                    tooltip_title: dstr.to_string(),
                    keys: k,
                    clicks: c,
                    days_span: 1,
                }
            })
            .collect();
    }

    // 默认今日 / 近 7 天：按近 7 日连续展示
    let start = history.len().saturating_sub(7);
    history[start..]
        .iter()
        .map(|day| {
            let dstr = day.get("date").and_then(Value::as_str).unwrap_or("");
            let (k, c) = read_pair(day);
            TrendBarPoint {
                axis_label: dstr.get(5..).unwrap_or(dstr).to_string(),
                tooltip_title: dstr.to_string(),
                keys: k,
                clicks: c,
                days_span: 1,
            }
        })
        .collect()
}

/// 非线性平方根热力色阶 (`intensity.powf(0.45)`)：静谧微灰 -> 清雅天蓝 -> 浓郁信号蓝 -> 炽热琥珀橙
fn compute_keycap_heat_colors(count: u64, max_hits: u64, pal: GpuiPalette) -> (Hsla, Hsla, Hsla) {
    if count == 0 || max_hits == 0 {
        return (pal.kbd_bg, pal.kbd_border, pal.text_muted);
    }
    let intensity = (count as f32 / max_hits.max(1) as f32).clamp(0.0, 1.0);
    let s = intensity.powf(0.45);

    if s < 0.28 {
        let t = s / 0.28;
        let alpha = if pal.dark {
            (46.0 + t * 48.0).round() as u8
        } else {
            (38.0 + t * 46.0).round() as u8
        };
        let bg = hex_alpha(0x38BDF8, alpha);
        let border = hex_alpha(if pal.dark { 0x38BDF8 } else { 0x0284C7 }, if pal.dark { 0x7A } else { 0x5A });
        let fg = if pal.dark { Hsla::from(rgb(0xE0F2FE)) } else { Hsla::from(rgb(0x0C4A6E)) };
        (bg, border, fg)
    } else if s < 0.60 {
        let t = (s - 0.28) / 0.32;
        let alpha = (108.0 + t * 92.0).round() as u8;
        let base_hex = if pal.dark { 0x3B82F6 } else { 0x2563EB };
        let bg = hex_alpha(base_hex, alpha);
        let border = hex_alpha(if pal.dark { 0x60A5FA } else { 0x1D4ED8 }, 0xA8);
        let fg = if pal.dark || t > 0.35 {
            pal.on_accent
        } else {
            Hsla::from(rgb(0x1E3A8A))
        };
        (bg, border, fg)
    } else if s < 0.85 {
        let t = (s - 0.60) / 0.25;
        let alpha = (165.0 + t * 75.0).round() as u8;
        let bg = hex_alpha(0xF59E0B, alpha);
        let border = hex_alpha(if pal.dark { 0xFBBF24 } else { 0xD97706 }, 0xCC);
        (bg, border, pal.on_accent)
    } else {
        (
            Hsla::from(rgb(0xEA580C)),
            Hsla::from(rgb(0xFDBA74)),
            pal.on_accent,
        )
    }
}

fn vk_to_canonical_entry(vk: u32) -> (u32, String) {
    match vk {
        0x08 => (0x08, "Backspace".to_string()),
        0x09 => (0x09, "Tab".to_string()),
        0x0D => (0x0D, "Enter".to_string()),
        0x10D => (0x10D, "NumEnter".to_string()),
        0x13 => (0x13, "Pause".to_string()),
        0x14 => (0x14, "CapsLock".to_string()),
        0x1B => (0x1B, "Esc".to_string()),
        0x20 => (0x20, "Space".to_string()),
        0x21 => (0x21, "PgUp".to_string()),
        0x22 => (0x22, "PgDn".to_string()),
        0x23 => (0x23, "End".to_string()),
        0x24 => (0x24, "Home".to_string()),
        0x25 => (0x25, "Left".to_string()),
        0x26 => (0x26, "Up".to_string()),
        0x27 => (0x27, "Right".to_string()),
        0x28 => (0x28, "Down".to_string()),
        0x2C => (0x2C, "PrtSc".to_string()),
        0x2D => (0x2D, "Insert".to_string()),
        0x2E => (0x2E, "Delete".to_string()),
        0x30..=0x39 => (vk, char::from_u32(vk).unwrap_or('0').to_string()),
        0x41..=0x5A => (vk, char::from_u32(vk).unwrap_or('A').to_string()),
        0x5B => (0x5B, "LWin".to_string()),
        0x5C => (0x5C, "RWin".to_string()),
        0x5D => (0x5D, "Menu".to_string()),
        0x60..=0x69 => (vk, format!("Num {}", vk - 0x60)),
        0x6A => (0x6A, "Num *".to_string()),
        0x6B => (0x6B, "Num +".to_string()),
        0x6D => (0x6D, "Num -".to_string()),
        0x6E => (0x6E, "Num .".to_string()),
        0x6F => (0x6F, "Num /".to_string()),
        0x70..=0x7B => (vk, format!("F{}", vk - 0x6F)),
        0x90 => (0x90, "NumLock".to_string()),
        0x91 => (0x91, "ScrLock".to_string()),
        0x10 | 0xA0 => (0xA0, "LShift".to_string()),
        0xA1 => (0xA1, "RShift".to_string()),
        0x11 | 0xA2 => (0xA2, "LCtrl".to_string()),
        0xA3 => (0xA3, "RCtrl".to_string()),
        0x12 | 0xA4 => (0xA4, "LAlt".to_string()),
        0xA5 => (0xA5, "RAlt".to_string()),
        0xBA => (0xBA, ";".to_string()),
        0xBB => (0xBB, "=".to_string()),
        0xBC => (0xBC, ",".to_string()),
        0xBD => (0xBD, "-".to_string()),
        0xBE => (0xBE, ".".to_string()),
        0xBF => (0xBF, "/".to_string()),
        0xC0 => (0xC0, "`".to_string()),
        0xDB => (0xDB, "[".to_string()),
        0xDC => (0xDC, "\\".to_string()),
        0xDD => (0xDD, "]".to_string()),
        0xDE => (0xDE, "'".to_string()),
        other => (other, format!("VK_{other}")),
    }
}

fn build_top_keys_ranking(vk_counts: &HashMap<u32, u64>) -> Vec<(String, u64)> {
    let mut merged: HashMap<u32, (String, u64)> = HashMap::new();
    for (&vk, &cnt) in vk_counts {
        if cnt == 0 {
            continue;
        }
        let (canon, label) = vk_to_canonical_entry(vk);
        merged
            .entry(canon)
            .and_modify(|(_, sum)| *sum = sum.saturating_add(cnt))
            .or_insert((label, cnt));
    }
    let mut list: Vec<(String, u64)> = merged.into_values().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list
}
