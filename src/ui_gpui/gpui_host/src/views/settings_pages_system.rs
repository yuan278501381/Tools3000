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

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgb, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::normalize_plugin_id;

use super::{
    icon_button, metric_tile, std_button, t3k_btn_icon, ActiveModal, SettingsAppView,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::theme_bridge::{detect_system_dark_mode, hex_alpha, GpuiPalette, ACCENT_PRESETS};
use crate::ui_primitives::{
    elevated_card, gradient_hero_card, header_icon_badge, kbd_combo, mono_nav_icon,
    pipeline_flow_chips, pulsing_status_pill, section_heading, status_pill, BTN_H_COMPACT,
    BTN_H_STANDARD,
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
        let theme_cards: &[(&str, &str, &str, bool, bool)] = &[
            ("system", "跟随系统", "日夜自动同步", false, true),
            ("light", "雪花石浅色", "通透明净工坊", false, false),
            ("dark", "黑曜微晶深色", "低眩光专注夜空", true, false),
        ];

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
            .unwrap_or("system")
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
            .gap(px(18.0))
            // 1. 外观与材质（3 仿真窗体预览卡 + 6 色强调珠）
            .child(
                elevated_card(pal)
                    .p(px(20.0))
                    .gap(px(16.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(15.0)).font_weight(FontWeight::BOLD).child("外观与材质"))
                                    .child(div().text_size(px(12.5)).text_color(pal.text_secondary).child("深浅双主题与 6 款高定主题强调色全域即时联动")),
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
                            .gap(px(12.0))
                            .children(theme_cards.iter().map(|(mid, label, sub, is_dark, is_split)| {
                                let selected = self.theme_mode == *mid;
                                let mode_id = (*mid).to_string();
                                let render_mini_pane = |dark_side: bool| {
                                    let bg = if dark_side { rgb(0x0E131E) } else { rgb(0xF3F5F9) };
                                    let side_bg = if dark_side { rgb(0x141B29) } else { rgb(0xE6EAF2) };
                                    let card_bg = if dark_side { rgb(0x1B2334) } else { rgb(0xFFFFFF) };
                                    let line_col = if dark_side { rgb(0x334155) } else { rgb(0xCBD5E1) };
                                    h_flex()
                                        .flex_1()
                                        .h_full()
                                        .bg(bg)
                                        .child(
                                            v_flex()
                                                .w(px(28.0))
                                                .h_full()
                                                .bg(side_bg)
                                                .p(px(6.0))
                                                .gap(px(4.0))
                                                .child(div().w(px(14.0)).h(px(4.0)).rounded(px(2.0)).bg(pal.accent))
                                                .child(div().w(px(12.0)).h(px(3.0)).rounded(px(2.0)).bg(line_col))
                                                .child(div().w(px(10.0)).h(px(3.0)).rounded(px(2.0)).bg(line_col)),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .p(px(7.0))
                                                .gap(px(5.0))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .h(px(22.0))
                                                        .rounded(px(5.0))
                                                        .bg(card_bg)
                                                        .p(px(5.0))
                                                        .child(div().w(px(28.0)).h(px(5.0)).rounded(px(3.0)).bg(pal.accent)),
                                                )
                                                .child(div().w_full().flex_1().rounded(px(5.0)).bg(card_bg)),
                                        )
                                };

                                v_flex()
                                    .id(SharedString::from(format!("theme-card-{mid}")))
                                    .flex_1()
                                    .p(px(10.0))
                                    .rounded(px(12.0))
                                    .cursor_pointer()
                                    .bg(if selected { pal.accent_soft } else { pal.surface_elevated })
                                    .border_2()
                                    .border_color(if selected { pal.accent } else { pal.border_hairline })
                                    .gap(px(8.0))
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
                                            .h(px(64.0))
                                            .w_full()
                                            .rounded(px(8.0))
                                            .overflow_hidden()
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .child(render_mini_pane(*is_dark))
                                            .when(*is_split, |r| r.child(render_mini_pane(true))),
                                    )
                                    .child(
                                        v_flex()
                                            .items_center()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if selected { pal.accent } else { pal.text_primary })
                                                    .child(*label),
                                            )
                                            .child(div().text_size(px(11.8)).text_color(pal.text_muted).child(*sub)),
                                    )
                            })),
                    )
                    .child(
                        h_flex()
                            .pt(px(8.0))
                            .border_t_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child("全局主题强调色"))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .children(ACCENT_PRESETS.iter().map(|spec| {
                                        let active = self.accent == spec.id;
                                        let aid_s = spec.id.to_string();
                                        h_flex()
                                            .id(SharedString::from(format!("accent-{}", spec.id)))
                                            .h(px(32.0))
                                            .px(px(11.0))
                                            .rounded(px(99.0))
                                            .gap(px(6.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                            .border_1()
                                            .border_color(if active { pal.accent } else { pal.border_hairline })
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
                                            .child(div().size(px(11.0)).rounded(px(99.0)).bg(rgb(spec.hex)))
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                    .text_color(if active { pal.accent } else { pal.text_primary })
                                                    .child(spec.label_zh),
                                            )
                                    })),
                            ),
                    ),
            )
            // 2. 默认文件管理器与渲染引擎卡片
            .child(
                elevated_card(pal)
                    .p(px(18.0))
                    .gap(px(14.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                h_flex()
                                    .gap(px(12.0))
                                    .items_center()
                                    .child(header_icon_badge("folder-open", pal, 36.0, 18.0))
                                    .child(
                                        v_flex()
                                            .gap(px(2.0))
                                            .child(div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child("默认文件管理器协同"))
                                            .child(div().text_size(px(12.2)).text_color(pal.text_secondary).child(if fm_custom_exe.is_empty() {
                                                format!("当前模式：{fm_mode}（用于秒搜、截图历史与目录定位打开）")
                                            } else {
                                                format!("当前自定义程序：{fm_custom_exe}")
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("fm-browse-exe", "浏览自定义 EXE", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("folder"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text = Some(("独立预览模式无法浏览本地程序".into(), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                let q = this.pending_action_results.clone();
                                                call_rpc("settings", "general.browseFileManagerExe", json!({}), move |v| {
                                                    if let Ok(mut g) = q.lock() {
                                                        g.push(("_fm_browse_exe".to_string(), v));
                                                    }
                                                });
                                                this.schedule_poll_pump(24, 80, cx);
                                            })),
                                    )
                                    .child(
                                        std_button("fm-test-open", "测试打开", BTN_H_STANDARD)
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
                            .gap(px(8.0))
                            .flex_wrap()
                            .children(
                                [
                                    ("system", "Windows 资源管理器（默认）"),
                                    ("auto", "自动探测已安装第三方"),
                                    ("total_commander", "Total Commander"),
                                    ("directory_opus", "Directory Opus"),
                                    ("onecommander", "OneCommander"),
                                    ("files", "Files App"),
                                ]
                                .into_iter()
                                .map(|(id, lbl)| {
                                    let active = fm_mode.eq_ignore_ascii_case(id);
                                    let detected = fm_detected.iter().any(|d| {
                                        d.get("id").and_then(Value::as_str).map(|s| s.eq_ignore_ascii_case(id)).unwrap_or(false)
                                    });
                                    let next_id = id.to_string();
                                    std_button(
                                        SharedString::from(format!("fm-mode-{id}")),
                                        if detected { format!("{lbl} · 已探测") } else { lbl.to_string() },
                                        BTN_H_COMPACT,
                                    )
                                    .when(active, |b| b.primary())
                                    .when(!active, |b| b.outline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "general.updateFileManagerConfig",
                                            json!({ "mode": next_id }),
                                            format!("已切换默认文件管理器为：{lbl}"),
                                            "general",
                                            cx,
                                        );
                                    }))
                                }),
                            ),
                    ),
            )
            // 3. 界面渲染引擎热切卡片 + 数据目录信息
            .child(
                elevated_card(pal)
                    .p(px(18.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                h_flex()
                                    .gap(px(12.0))
                                    .items_center()
                                    .child(header_icon_badge("cpu", pal, 36.0, 18.0))
                                    .child(
                                        v_flex()
                                            .gap(px(2.0))
                                            .child(div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child("界面渲染引擎（原生 GPUI 与 WebView2 热切）"))
                                            .child(div().text_size(px(12.2)).text_color(pal.text_secondary).child(format!(
                                                "{} · {} · 当前宿主内存 {:.1} MB",
                                                self.diag.gpu.primary_adapter_name,
                                                if self.diag.warp_env_hint_applied { "WARP 软渲染" } else { "Direct3D 11 硬件加速" },
                                                current_working_set_mb()
                                            ))),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .child(
                                        std_button("engine-gpui", "GPUI 0.3 原生", BTN_H_STANDARD)
                                            .when(self.configured_engine == "gpui", |b| b.primary())
                                            .when(self.configured_engine != "gpui", |b| b.outline())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.switch_ui_engine("gpui", cx);
                                            })),
                                    )
                                    .child(
                                        std_button("engine-webview2", "WebView2 经典", BTN_H_STANDARD)
                                            .when(self.configured_engine == "webview2", |b| b.primary())
                                            .when(self.configured_engine != "webview2", |b| b.outline())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.switch_ui_engine("webview2", cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .pt(px(10.0))
                            .border_t_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(lucide_svg("hard-drive", 15.0).text_color(pal.text_muted))
                                    .child(div().text_size(px(12.2)).text_color(pal.text_secondary).child(format!("配置与数据目录：{data_dir}"))),
                            )
                            .child(
                                std_button("gen-open-datadir", "打开数据目录", BTN_H_COMPACT)
                                    .ghost()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action(
                                            "capture.openSaveDirectory",
                                            json!({ "directory": data_dir }),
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
            .p(px(20.0))
            .gap(px(14.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .gap(px(12.0))
                            .items_center()
                            .child(header_icon_badge("cloud", pal, 38.0, 19.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(15.0)).font_weight(FontWeight::BOLD).child("三通道云端配置备份与加密同步"))
                                    .child(div().text_size(px(12.2)).text_color(pal.text_secondary).child(
                                        self.backup_last_status
                                            .clone()
                                            .unwrap_or_else(|| "支持本地同步盘 / WebDAV / S3·R2·OSS，端到端 AES-256-GCM 加密".into()),
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .items_center()
                            .child(div().text_size(px(12.5)).text_color(pal.text_secondary).child("启用云备份"))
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
            // 三通道切换条
            .child(
                h_flex()
                    .p(px(3.5))
                    .rounded(px(10.0))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(4.0))
                    .children(providers.iter().map(|(pid, lbl)| {
                        let active = self.backup_provider == *pid;
                        let next_p = (*pid).to_string();
                        std_button(SharedString::from(format!("bak-prov-{pid}")), *lbl, BTN_H_COMPACT)
                            .flex_1()
                            .when(active, |b| b.primary())
                            .when(!active, |b| b.ghost())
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
                                        call_rpc("settings", "backup.browseDirectory", json!({}), move |v| {
                                            if let Ok(mut g) = q.lock() {
                                                g.push(("_backup_browse_folder".to_string(), v));
                                            }
                                        });
                                        this.schedule_poll_pump(24, 80, cx);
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
                                            json!({ "directory": dir }),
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
                                    let name = f.get("name").and_then(Value::as_str).unwrap_or("同步盘");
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
            // 端到端加密与保留策略
            .child(
                v_flex()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(lucide_svg("shield", 15.0).text_color(pal.accent))
                                    .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child("AES-256-GCM 端到端加密备份")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(14.0))
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(div().text_size(px(12.2)).text_color(pal.text_secondary).child("退出自动备份"))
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
            // 操作按钮条
            .child(
                h_flex()
                    .gap(px(8.0))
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
            // 已拉取的云端快照列表（支持一键恢复）
            .when(!self.backup_snapshots.is_empty(), |col| {
                col.child(
                    v_flex()
                        .gap(px(6.0))
                        .pt(px(8.0))
                        .border_t_1()
                        .border_color(pal.border_hairline)
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child(format!("可用云端快照 ({})", self.backup_snapshots.len())))
                        .children(self.backup_snapshots.iter().enumerate().map(|(i, snap)| {
                            let sid = snap.get("id").or_else(|| snap.get("snapshotId")).and_then(Value::as_str).unwrap_or("").to_string();
                            let title = snap.get("createdAt").or_else(|| snap.get("name")).and_then(Value::as_str).unwrap_or(&sid).to_string();
                            let sid_btn = sid.clone();
                            h_flex()
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(9.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(lucide_svg("archive", 15.0).text_color(pal.accent))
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
            .p(px(18.0))
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .items_center()
                            .child(header_icon_badge("shield", pal, 34.0, 17.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child("全局免打扰排除应用名单"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_secondary).child("当以下进程位于前台时，自动静默全局热键与输入钩子（如全屏竞技游戏、专业软件）")),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(8.0))
                    .child(div().flex_1().child(Input::new(&self.global_excl_input).cleanable(true)))
                    .child(
                        std_button("add-global-excl", "添加排除进程", BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("plus"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let proc_name = this.global_excl_input.read(cx).value().trim().to_string();
                                if proc_name.is_empty() {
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
                    .text_size(px(12.2))
                    .text_color(pal.text_muted)
                    .child("暂无自定义排除应用；在上方输入进程名（例如 game.exe）即可添加")
                    .into_any_element()
            } else {
                h_flex()
                    .gap(px(8.0))
                    .flex_wrap()
                    .children(self.global_exclusions.iter().enumerate().map(|(i, app)| {
                        let app_rm = app.clone();
                        h_flex()
                            .h(px(30.0))
                            .px(px(10.0))
                            .rounded(px(99.0))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .gap(px(6.0))
                            .items_center()
                            .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).child(app.clone()))
                            .child(
                                div()
                                    .id(SharedString::from(format!("rm-gexcl-{i}")))
                                    .cursor_pointer()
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
                                    }))
                                    .child(lucide_svg("x", 13.0).text_color(pal.text_muted)),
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
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            h_flex()
                                .gap(px(10.0))
                                .items_center()
                                .child(lucide_svg("circle-alert", 18.0).text_color(pal.accent))
                                .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child("部分底层模块变更需要重启 Tools3000 主程序后完全生效")),
                        )
                        .child(
                            std_button("plugins-restart-app", "立即重启生效", BTN_H_STANDARD)
                                .primary()
                                .icon(t3k_btn_icon("refresh-cw"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action("app.restart", json!({}), "正在重启 Tools3000...".into(), cx);
                                })),
                        ),
                )
            })
            // 顶部统计与筛选栏
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .children([
                                ("all", format!("全部 ({total_count})")),
                                ("enabled", format!("已启用 ({enabled_count})")),
                                ("disabled", format!("已停用 ({})", total_count.saturating_sub(enabled_count))),
                            ].into_iter().map(|(fid, lbl)| {
                                let active = self.plugins_filter == fid;
                                std_button(SharedString::from(format!("plg-flt-{fid}")), lbl, BTN_H_STANDARD)
                                    .when(active, |b| b.primary())
                                    .when(!active, |b| b.outline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.plugins_filter = fid;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        std_button("plg-refresh", "刷新模块状态", BTN_H_STANDARD)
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
                        .gap(px(8.0))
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
                                    .px(px(18.0))
                                    .py(px(14.0))
                                    .when(idx > 0, |el| el.border_t_1().border_color(pal.border_hairline))
                                    .gap(px(12.0))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(12.0))
                                            .child(
                                                h_flex()
                                                    .flex_1()
                                                    .min_w(px(240.0))
                                                    .gap(px(12.0))
                                                    .items_center()
                                                    .child(mono_nav_icon(m.icon, enabled, pal, 19.0))
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .gap(px(2.5))
                                                            .child(
                                                                h_flex()
                                                                    .gap(px(8.0))
                                                                    .items_center()
                                                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(m.name_zh))
                                                                    .child(status_pill(
                                                                        if enabled { pal.success } else { pal.text_muted },
                                                                        if enabled { "运行中" } else { "已停用" },
                                                                        pal,
                                                                    )),
                                                            )
                                                            .child(div().text_size(px(12.2)).text_color(pal.text_secondary).child(m.desc_zh)),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(10.0))
                                                    .items_center()
                                                    .when(enabled && page_target.is_some(), |r| {
                                                        let target = page_target.unwrap();
                                                        r.child(
                                                            std_button(SharedString::from(format!("plg-go-{mod_id}")), "直达配置", BTN_H_COMPACT)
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
                                    // QuickLook 专属内嵌 4 第三方文件管理器适配开关
                                    .when(is_ql && enabled, |card| {
                                        card.child(
                                            v_flex()
                                                .p(px(12.0))
                                                .rounded(px(10.0))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(8.0))
                                                .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("第三方文件管理器空格预览适配"))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .when(is_narrow, |d| d.flex_col())
                                                        .when(!is_narrow, |d| d.flex_row().flex_wrap())
                                                        .gap(px(10.0))
                                                        .children(ql_adapters.iter().map(|(key, lbl)| {
                                                            let checked = self
                                                                .quicklook_adapters
                                                                .get(*key)
                                                                .and_then(Value::as_bool)
                                                                .unwrap_or(true);
                                                            let k_str = *key;
                                                            h_flex()
                                                                .px(px(12.0))
                                                                .py(px(8.0))
                                                                .rounded(px(8.0))
                                                                .bg(pal.surface_bg)
                                                                .border_1()
                                                                .border_color(pal.border_hairline)
                                                                .gap(px(10.0))
                                                                .items_center()
                                                                .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(*lbl))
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
            .gap(px(16.0))
            // 健康概览 KPI 行 + 操作栏
            .child(
                elevated_card(pal)
                    .p(px(18.0))
                    .gap(px(14.0))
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
                    .child(
                        h_flex()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(domain_tabs.iter().map(|(did, lbl)| {
                                        let active = self.hotkey_filter_domain == *did;
                                        std_button(SharedString::from(format!("hk-dom-{did}")), *lbl, BTN_H_COMPACT)
                                            .when(active, |b| b.primary())
                                            .when(!active, |b| b.outline())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.hotkey_filter_domain = did;
                                                cx.notify();
                                            }))
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .child(
                                        std_button("hk-recheck", "重新检测冲突", BTN_H_STANDARD)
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
                                            BTN_H_STANDARD,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("shield"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.hotkey_exclusions_open = !this.hotkey_exclusions_open;
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    ),
            )
            .when(self.hotkey_exclusions_open, |col| {
                col.child(self.render_global_exclusions_card(pal, cx))
            })
            // 7 大业务域热键卡片
            .children(grouped.into_iter().map(|(title, list)| {
                v_flex()
                    .gap(px(8.0))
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
                                .px(px(18.0))
                                .py(px(12.0))
                                .when(idx > 0, |r| r.border_t_1().border_color(pal.border_hairline))
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .gap(px(2.0))
                                        .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                                        .when(conflict, |c| {
                                            c.child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.danger)
                                                    .child(format!("与系统或应用冲突：{conflict_with}")),
                                            )
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(if is_rec {
                                            div()
                                                .id(SharedString::from(format!("hkp-rec-{idx}-{name}")))
                                                .h(px(BTN_H_STANDARD))
                                                .px(px(14.0))
                                                .rounded(px(9.0))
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
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.accent)
                                                        .child("按下新组合键... (Esc 取消)"),
                                                )
                                                .into_any_element()
                                        } else {
                                            div()
                                                .id(SharedString::from(format!("hkp-btn-{idx}-{name}")))
                                                .h(px(BTN_H_STANDARD))
                                                .px(px(10.0))
                                                .rounded(px(9.0))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(if conflict { pal.danger } else { pal.border_subtle })
                                                .hover(|s| s.bg(pal.surface_hover).border_color(pal.accent_border))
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
                                                    BTN_H_STANDARD,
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
            .gap(px(16.0))
            // GPU 渐变 Hero 横幅
            .child(
                gradient_hero_card(pal).child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(14.0))
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w(px(260.0))
                                .gap(px(14.0))
                                .items_center()
                                .child(header_icon_badge("zap", pal, 46.0, 22.0))
                                .child(
                                    v_flex()
                                        .gap(px(4.0))
                                        .child(div().text_size(px(16.0)).font_weight(FontWeight::BOLD).child("多模态动作流引擎 & 上下文超级面板"))
                                        .child(div().text_size(px(12.5)).text_color(pal.text_secondary).child("自由编排「输入源 -> 清洗/OCR/翻译 -> 原位替换/剪贴板/入待办」，支持快捷键与超级面板一键复用")),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .flex_wrap()
                                .child(kbd_combo("Alt+Q", pal))
                                .child(
                                    std_button("wf-open-superpanel", "立即体验超级面板", BTN_H_STANDARD)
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
                                        if self.wf_create_open { "收起表单" } else { "新建自定义动作流" },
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
            // 内嵌新建自定义动作流表单
            .when(self.wf_create_open, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(18.0))
                        .gap(px(12.0))
                        .child(div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child("编排新的自定义动作流"))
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
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(div().w(px(72.0)).text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("1. 输入源"))
                                        .children(input_opts.iter().map(|(val, lbl)| {
                                            let active = self.wf_new_input == *val;
                                            std_button(SharedString::from(format!("wf-in-{val}")), *lbl, BTN_H_COMPACT)
                                                .when(active, |b| b.primary())
                                                .when(!active, |b| b.outline())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.wf_new_input = val;
                                                    cx.notify();
                                                }))
                                        })),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(div().w(px(72.0)).text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("2. 处理步"))
                                        .children(step_opts.iter().map(|(val, lbl)| {
                                            let active = self.wf_new_step == *val;
                                            std_button(SharedString::from(format!("wf-st-{val}")), *lbl, BTN_H_COMPACT)
                                                .when(active, |b| b.primary())
                                                .when(!active, |b| b.outline())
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
                                        .child(div().w(px(72.0)).text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("3. 输出端"))
                                        .children(out_opts.iter().map(|(val, lbl)| {
                                            let active = self.wf_new_output == *val;
                                            std_button(SharedString::from(format!("wf-out-{val}")), *lbl, BTN_H_COMPACT)
                                                .when(active, |b| b.primary())
                                                .when(!active, |b| b.outline())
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
                                        .primary()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let name = this.wf_name_input.read(cx).value().trim().to_string();
                                            if name.is_empty() {
                                                this.toast_text = Some(("请先填写动作流名称".into(), true));
                                                cx.notify();
                                                return;
                                            }
                                            let desc = this.wf_desc_input.read(cx).value().trim().to_string();
                                            let payload = json!({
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
            // 动作流列表（全部内置 + 自定义）
            .child(section_heading(format!("已注册动作流 ({})", items.len()), pal))
            .child(
                v_flex()
                    .gap(px(10.0))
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

                        elevated_card(pal)
                            .p(px(16.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(14.0))
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w(px(260.0))
                                            .gap(px(12.0))
                                            .items_start()
                                            .child(header_icon_badge("zap", pal, 38.0, 18.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .gap(px(6.0))
                                                    .child(
                                                        h_flex()
                                                            .gap(px(8.0))
                                                            .items_center()
                                                            .child(div().text_size(px(14.2)).font_weight(FontWeight::BOLD).child(name))
                                                            .child(
                                                                div()
                                                                    .px(px(8.0))
                                                                    .py(px(1.5))
                                                                    .rounded(px(99.0))
                                                                    .bg(if is_builtin { pal.accent_soft } else { pal.surface_elevated })
                                                                    .text_size(px(11.5))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(if is_builtin { pal.accent } else { pal.text_secondary })
                                                                    .child(if is_builtin { "官方预设" } else { "自定义" }),
                                                            ),
                                                    )
                                                    .when(!desc.is_empty(), |c| {
                                                        c.child(div().text_size(px(12.2)).text_color(pal.text_secondary).child(desc))
                                                    })
                                                    .child(pipeline_flow_chips(&chip_steps, pal)),
                                            ),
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
                                                std_button(SharedString::from(format!("wf-run-{idx}")), "立即运行", BTN_H_STANDARD)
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
                                                    icon_button(
                                                        SharedString::from(format!("wf-del-{idx}")),
                                                        "trash-2",
                                                        "删除自定义动作流",
                                                        BTN_H_STANDARD,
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
                                    ),
                            )
                    })),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 5. 按键统计工作台 (stats) — KPI + 单一强调色物理键盘热力图 + 趋势柱状图 + Top 10
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_stats_page(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 按当前时间维度聚合指标与键位频次映射
        let (total_keys, total_shortcuts, total_clicks, key_counts) = self.aggregate_stats_view();

        let mut top_keys: Vec<(String, u64)> = key_counts.iter().map(|(k, v)| (k.clone(), *v)).collect();
        top_keys.sort_by(|a, b| b.1.cmp(&a.1));
        let top_key_label = top_keys
            .first()
            .map(|(k, c)| format!("{k} ({c})"))
            .unwrap_or_else(|| "暂无记录".into());
        let max_key_hits = top_keys.first().map(|(_, c)| *c).unwrap_or(1).max(1);

        let qwerty_rows: &[&[&str]] = &[
            &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "Back"],
            &["Tab", "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P"],
            &["Caps", "A", "S", "D", "F", "G", "H", "J", "K", "L", "Enter"],
            &["Shift", "Z", "X", "C", "V", "B", "N", "M", "Ctrl", "Alt", "Space"],
        ];

        let max_day_hits = self
            .stats_history
            .iter()
            .map(|d| d.get("keyCount").or_else(|| d.get("totalKeystrokes")).and_then(Value::as_u64).unwrap_or(0))
            .max()
            .unwrap_or(1)
            .max(1);

        v_flex()
            .gap(px(16.0))
            // 时间维度切换 + 刷新 + 清空今日
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .children([
                                ("today", "今日"),
                                ("7d", "近 7 天"),
                                ("30d", "近 30 天"),
                                ("total", "累计总计"),
                            ].into_iter().map(|(rid, lbl)| {
                                let active = self.stats_range == rid;
                                std_button(SharedString::from(format!("stats-rng-{rid}")), lbl, BTN_H_STANDARD)
                                    .when(active, |b| b.primary())
                                    .when(!active, |b| b.outline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.stats_range = rid;
                                        this.fetch_domain_for_page("stats", cx);
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(
                                std_button("stats-refresh", "刷新数据", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_domain_for_page("stats", cx);
                                    })),
                            )
                            .child(
                                std_button("stats-clear-today", "清空今日统计", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "stats.clearToday",
                                            json!({}),
                                            "已清空今日敲击与点击统计",
                                            "stats",
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 4 张大数字 KPI 卡
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(12.0))
                    .child(metric_tile("键盘总敲击", total_keys.to_string(), None, true, pal))
                    .child(metric_tile("组合快捷键", total_shortcuts.to_string(), None, false, pal))
                    .child(metric_tile("鼠标点击次数", total_clicks.to_string(), None, false, pal))
                    .child(metric_tile("最高频按键", top_key_label, None, false, pal)),
            )
            // 物理键盘热力图（单一全局主题强调色梯度）
            .child(
                elevated_card(pal)
                    .p(px(20.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(15.0)).font_weight(FontWeight::BOLD).child("物理键盘敲击热力图"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("颜色深度按当前周期内各按键频次线性映射")),
                    )
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .children(qwerty_rows.iter().map(|row_keys| {
                                h_flex()
                                    .gap(px(6.0))
                                    .children(row_keys.iter().map(|k| {
                                        let hits = lookup_key_heat(&key_counts, k);
                                        let ratio = (hits as f32 / max_key_hits as f32).clamp(0.0, 1.0);
                                        let alpha_u8 = if hits == 0 {
                                            0u8
                                        } else {
                                            (28.0 + ratio * 180.0).round() as u8
                                        };
                                        let bg = if hits == 0 {
                                            pal.surface_elevated
                                        } else {
                                            hex_alpha(pal.accent_hex, alpha_u8)
                                        };
                                        let fg = if ratio > 0.55 { pal.on_accent } else { pal.text_primary };
                                        v_flex()
                                            .flex_1()
                                            .h(px(44.0))
                                            .rounded(px(8.0))
                                            .bg(bg)
                                            .border_1()
                                            .border_color(if hits > 0 { pal.accent_border } else { pal.border_hairline })
                                            .items_center()
                                            .justify_center()
                                            .gap(px(1.0))
                                            .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child(*k))
                                            .when(hits > 0, |c| {
                                                c.child(div().text_size(px(10.5)).text_color(fg).child(hits.to_string()))
                                            })
                                    }))
                            })),
                    ),
            )
            // 每日趋势柱状图 + Top 10 排行
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(14.0))
                    .child(
                        elevated_card(pal)
                            .flex_1()
                            .p(px(18.0))
                            .gap(px(12.0))
                            .child(div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child("每日敲击趋势"))
                            .child(if self.stats_history.is_empty() {
                                div()
                                    .h(px(120.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.5))
                                    .text_color(pal.text_muted)
                                    .child("暂无历史趋势样本，日常使用后将自动按日汇总")
                                    .into_any_element()
                            } else {
                                h_flex()
                                    .h(px(136.0))
                                    .items_end()
                                    .gap(px(6.0))
                                    .children(self.stats_history.iter().rev().take(14).rev().map(|day| {
                                        let cnt = day.get("keyCount").or_else(|| day.get("totalKeystrokes")).and_then(Value::as_u64).unwrap_or(0);
                                        let date_s = day.get("date").and_then(Value::as_str).unwrap_or("");
                                        let short_d = date_s.get(5..).unwrap_or(date_s).to_string();
                                        let bar_h = ((cnt as f32 / max_day_hits as f32) * 92.0).max(6.0);
                                        v_flex()
                                            .flex_1()
                                            .items_center()
                                            .justify_end()
                                            .gap(px(4.0))
                                            .child(div().w_full().max_w(px(28.0)).h(px(bar_h)).rounded(px(6.0)).bg(pal.accent))
                                            .child(div().text_size(px(10.5)).text_color(pal.text_muted).child(short_d))
                                    }))
                                    .into_any_element()
                            }),
                    )
                    .child(
                        elevated_card(pal)
                            .flex_1()
                            .p(px(18.0))
                            .gap(px(10.0))
                            .child(div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child("Top 10 高频按键排行"))
                            .child(if top_keys.is_empty() {
                                div().text_size(px(12.5)).text_color(pal.text_muted).child("暂无按键频次明细").into_any_element()
                            } else {
                                v_flex()
                                    .gap(px(7.0))
                                    .children(top_keys.into_iter().take(10).map(|(k, c)| {
                                        let pct = ((c as f32 / max_key_hits as f32) * 100.0).clamp(4.0, 100.0);
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(div().w(px(58.0)).text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).child(k))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .h(px(8.0))
                                                    .rounded(px(99.0))
                                                    .bg(pal.surface_elevated)
                                                    .overflow_hidden()
                                                    .child(div().w(gpui_kit::relative(pct / 100.0)).h_full().rounded(px(99.0)).bg(pal.accent)),
                                            )
                                            .child(div().w(px(48.0)).text_right().text_size(px(12.0)).text_color(pal.text_secondary).child(c.to_string()))
                                    }))
                                    .into_any_element()
                            }),
                    ),
            )
    }

    fn aggregate_stats_view(&self) -> (u64, u64, u64, std::collections::HashMap<String, u64>) {
        let mut key_map = std::collections::HashMap::new();
        let read_src = |v: &Value, km: &mut std::collections::HashMap<String, u64>| -> (u64, u64, u64) {
            let keys = v
                .get("keyCount")
                .or_else(|| v.get("totalKeystrokes"))
                .or_else(|| v.get("keystrokes"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let shortcuts = v
                .get("shortcutCount")
                .or_else(|| v.get("totalShortcuts"))
                .or_else(|| v.get("shortcuts"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let clicks = v
                .get("mouseClicks")
                .or_else(|| v.get("totalClicks"))
                .or_else(|| v.get("leftClicks"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if let Some(obj) = v
                .get("keyCounts")
                .or_else(|| v.get("keyHeatmap"))
                .and_then(Value::as_object)
            {
                for (k, c) in obj {
                    if let Some(n) = c.as_u64() {
                        *km.entry(k.clone()).or_insert(0) += n;
                    }
                }
            }
            (keys, shortcuts, clicks)
        };

        match self.stats_range {
            "today" => {
                let (k, s, c) = read_src(&self.stats_today, &mut key_map);
                (k, s, c, key_map)
            }
            "total" => {
                let (k, s, c) = read_src(&self.stats_total, &mut key_map);
                (k, s, c, key_map)
            }
            _ => {
                let mut tk = 0u64;
                let mut ts = 0u64;
                let mut tc = 0u64;
                for day in &self.stats_history {
                    let (k, s, c) = read_src(day, &mut key_map);
                    tk += k;
                    ts += s;
                    tc += c;
                }
                (tk, ts, tc, key_map)
            }
        }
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
            // 一键释放内存控制卡
            .child(
                elevated_card(pal)
                    .p(px(18.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                h_flex()
                                    .gap(px(12.0))
                                    .items_center()
                                    .child(header_icon_badge("memory-stick", pal, 38.0, 19.0))
                                    .child(
                                        v_flex()
                                            .gap(px(2.0))
                                            .child(div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child("冷路径物理内存主动修剪"))
                                            .child(div().text_size(px(12.2)).text_color(pal.text_secondary).child("立即将闲置渲染缓冲与历史工作集归还给 Windows 内存管理器，不影响正在监听的服务")),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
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
            // 跨硬件自适应资源治理策略清单
            .child(section_heading("跨硬件自适应资源治理策略（实时生效）", pal))
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .children(policy_rows.into_iter().enumerate().map(|(i, (k, v))| {
                        h_flex()
                            .w_full()
                            .px(px(18.0))
                            .py(px(12.0))
                            .when(i > 0, |r| r.border_t_1().border_color(pal.border_hairline))
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(13.2)).font_weight(FontWeight::MEDIUM).child(k))
                            .child(
                                div()
                                    .px(px(10.0))
                                    .py(px(3.0))
                                    .rounded(px(7.0))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent)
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
            .gap(px(16.0))
            // 品牌 Hero 卡片
            .child(
                gradient_hero_card(pal).child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(16.0))
                        .child(
                            h_flex()
                                .gap(px(16.0))
                                .items_center()
                                .child(header_icon_badge("sparkles", pal, 52.0, 26.0))
                                .child(
                                    v_flex()
                                        .gap(px(4.0))
                                        .child(
                                            h_flex()
                                                .gap(px(10.0))
                                                .items_center()
                                                .child(div().text_size(px(20.0)).font_weight(FontWeight::BOLD).child("Tools3000"))
                                                .child(
                                                    div()
                                                        .px(px(10.0))
                                                        .py(px(2.5))
                                                        .rounded(px(99.0))
                                                        .bg(pal.accent)
                                                        .text_size(px(12.0))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(pal.on_accent)
                                                        .child(format!("v{ver}")),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.8))
                                                .text_color(pal.text_secondary)
                                                .child(format!("原生 Windows 桌面效率套件 · {arch} · 构建 {build_date} · GPUI 0.3.0")),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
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
                    .p(px(18.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                h_flex()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(if has_update {
                                        pulsing_status_pill("about-upd-dot", pal.accent, format!("发现新版本 v{latest_ver}"), pal)
                                    } else {
                                        status_pill(pal.success, "当前已是最新版本", pal)
                                    })
                                    .child(div().text_size(px(12.5)).text_color(pal.text_secondary).child(format!("通道状态：{upd_status}"))),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .when(has_update && !ready_install, |r| {
                                        r.child(
                                            std_button("about-dl-upd", "下载更新包", BTN_H_STANDARD)
                                                .primary()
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
                                                .primary()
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
                    .p(px(18.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .items_center()
                            .child(header_icon_badge("shield", pal, 34.0, 17.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child("隐私安全零采集声明与心跳载荷透明预览"))
                                    .child(div().text_size(px(12.2)).text_color(pal.text_secondary).child("Tools3000 绝不上传剪贴板、截图、文件名或硬件指纹；匿名版本心跳仅含版本号与架构")),
                            ),
                    )
                    .child(
                        div()
                            .p(px(12.0))
                            .rounded(px(9.0))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .text_size(px(12.0))
                            .text_color(pal.text_secondary)
                            .child(ping_preview),
                    ),
            )
            // GPL-3.0 开源协议与作者署名
            .child(
                elevated_card(pal)
                    .p(px(18.0))
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child("开源许可与法定版权声明"))
                            .child(div().text_size(px(12.5)).text_color(pal.text_primary).child("Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors"))
                            .child(div().text_size(px(12.2)).text_color(pal.text_secondary).child("本软件依据 GNU General Public License v3.0 (GPL-3.0) 开源协议发布，作者署名：Yy1 (@yuan278501381)。")),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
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
                                    .primary()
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

fn lookup_key_heat(map: &std::collections::HashMap<String, u64>, label: &str) -> u64 {
    if let Some(&v) = map.get(label) {
        return v;
    }
    let upper = label.to_ascii_uppercase();
    for (k, v) in map {
        let ku = k.to_ascii_uppercase();
        if ku == upper
            || (upper == "BACK" && ku == "BACKSPACE")
            || (upper == "CAPS" && (ku == "CAPSLOCK" || ku == "CAPITAL"))
            || (upper == "ENTER" && ku == "RETURN")
        {
            return *v;
        }
    }
    0
}
