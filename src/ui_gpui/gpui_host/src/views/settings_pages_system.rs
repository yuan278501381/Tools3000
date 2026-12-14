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
//   5. stats       — 自然日/月零敲击补齐、GPUI 原生 Fritsch-Carlson 单调贝塞尔面积曲线图、
//                    持久化 104/87/60 物理机械键盘热力图、原生矢量火焰峰值标记、二次确认清空；
//   6. performance — 实时双进程遥测、4 维全中文硬件自适应画像、3 大内存支柱、
//                    6 态机制筛选 + 6 架构层 22 项透明治理策略与设置直达；
//   7. about       — 旗舰品牌名片、完整中文化更新通道状态机、产品缘起 3 支柱与作者自述、
//                    官网透明双卡 (compare/stats)、可折叠 4 梯队技术栈矩阵、SignPath 致谢。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, fill, linear_color_stop, linear_gradient, point, px, rgb, size, Bounds, Context,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder,
    Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    default_value, find_setting_by_id, group_hotkey_names, hotkey_supports_app_exclusion,
    normalize_plugin_id, resolve_domain_value, resolve_hotkey_display_name, HotkeyDomainId,
    HOTKEY_DOMAIN_SPECS,
};

use super::{
    flat_trash_button, format_bytes_human, metric_tile, selectable_chip, std_button, t3k_btn_icon,
    ActiveModal, SettingsAppView,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::theme_bridge::{
    detect_system_dark_mode, find_accent_spec, hex_alpha, normalize_accent_id, GpuiPalette,
    SurfaceMaterial, ACCENT_PRESETS, MATERIAL_PRESETS,
};
use tools3000_win32_shell::probe_backdrop_capabilities;
use crate::ui_primitives::{
    elevated_card, flat_divider, gradient_hero_card, kbd_cap, kbd_combo,
    mono_nav_icon, pipeline_flow_chips, section_heading, segmented_item, segmented_track,
    status_pill, tools3000_brand_logo_framed, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP,
    R_CONTROL,
};
use crate::window_shell::current_working_set_mb;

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
        desc_zh: "独立任务栏固定原生待办应用、WAL 持久存储与 Microsoft To Do 无损导入",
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
                            "例如 C:\\Program Files\\TotalCmd\\TOTALCMD64.EXE",
                            window,
                            cx,
                        );
                        inp.update(cx, |st, cx| st.set_value(owned.clone(), window, cx));
                        self.ui_strings.insert("fm_browse_tab".into(), "custom".into());
                        self.toast_text = Some((format!("已选取程序路径：{owned}，点击「保存并启用」生效"), false));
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
                    "已自动保存配置并完成本次云端快照备份",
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
                    .unwrap_or("保存云备份草稿失败，未触发立即备份");
                self.toast_text = Some((err.to_string(), true));
            }
        }
        if let Some(res) = self.domains.remove("__i18n_action_res") {
            let ok = res.get("success").and_then(Value::as_bool).unwrap_or(true);
            let canceled = res.get("canceled").and_then(Value::as_bool).unwrap_or(false);
            if !canceled {
                if ok {
                    let msg = res
                        .get("message")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .or_else(|| {
                            res.get("path")
                                .and_then(Value::as_str)
                                .map(|p| format!("语言包操作完成：{p}"))
                        })
                        .unwrap_or_else(|| "自定义语言包操作已完成".to_string());
                    self.toast_text = Some((msg, false));
                    self.fetch_rpc_into("_custom_lang_packs", "i18n.listCustomPacks", json!({}), cx);
                    self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
                } else {
                    let err = res.get("error").and_then(Value::as_str).unwrap_or("语言包操作失败");
                    self.toast_text = Some((err.to_string(), true));
                }
            }
        }

        // 首次进入常规页静默拉取云备份密文保存标记（hasWebdavPassword / hasS3SecretKey / hasEncryptionPassphrase）
        if is_ipc_connected() && !self.ui_flags.get("backup_meta_requested").copied().unwrap_or(false) {
            self.ui_flags.insert("backup_meta_requested".into(), true);
            self.fetch_rpc_into("__backup_meta", "backup.getSettings", json!({}), cx);
        }

        let theme_cards: &[(&str, &str, bool, bool)] = &[
            ("system", "跟随系统", false, true),
            ("light", "浅色模式", false, false),
            ("dark", "深色模式", true, false),
        ];
        let canonical_accent = normalize_accent_id(&self.accent);
        let active_accent_label = find_accent_spec(canonical_accent).label_zh;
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

        v_flex()
            .gap(px(16.0))
            // 1. 外观与材质（中性主题预览卡 + 6 强调色 + 重开新手引导）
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
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child("明暗模式、5 档表面材质与 6 款现代宝石强调色全域即时联动"),
                                    ),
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
                                                    .child(*label),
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
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child("表面材质"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.8))
                                                    .text_color(pal.text_muted)
                                                    .child("全局同步至设置中心、秒搜与 To Do 窗口"),
                                            ),
                                    )
                                    .child(status_pill(
                                        if backdrop_cap.supports_win11_backdrop {
                                            pal.success
                                        } else {
                                            pal.warning
                                        },
                                        if backdrop_cap.supports_win11_backdrop {
                                            format!("Win11 硬件云母就绪 (Build {})", backdrop_cap.windows_build)
                                        } else {
                                            "当前环境自动平滑降级为纯净瓷纸".to_string()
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
                                        let tip_desc = if spec.requires_win11_dwm && !backdrop_cap.supports_win11_backdrop {
                                            format!("{}（{}）", spec.desc_zh, backdrop_cap.summary_zh)
                                        } else {
                                            spec.desc_zh.to_string()
                                        };
                                        // 迷你材质视觉小样条（一眼区分云母微光 / 深层云母 / 亚克力双层霜 / 纯净瓷纸 / 米杏暖纸）
                                        let swatch = match spec.material {
                                            SurfaceMaterial::Mica => h_flex()
                                                .h(px(26.0))
                                                .w_full()
                                                .rounded(px(5.0))
                                                .overflow_hidden()
                                                .bg(gpui_kit::linear_gradient(
                                                    135.0,
                                                    gpui_kit::linear_color_stop(
                                                        gpui_kit::Hsla::from(rgb(if pal.dark { 0x1E293B } else { 0xE0ECFF })),
                                                        0.0,
                                                    ),
                                                    gpui_kit::linear_color_stop(
                                                        gpui_kit::Hsla::from(rgb(if pal.dark { 0x2E1F47 } else { 0xF3E8FF })),
                                                        1.0,
                                                    ),
                                                ))
                                                .p(px(3.5))
                                                .child(
                                                    div()
                                                        .size_full()
                                                        .rounded(px(3.0))
                                                        .bg(if pal.dark {
                                                            hex_alpha(0x181B24, 0xA8)
                                                        } else {
                                                            hex_alpha(0xFFFFFF, 0xBA)
                                                        }),
                                                ),
                                            SurfaceMaterial::MicaAlt => h_flex()
                                                .h(px(26.0))
                                                .w_full()
                                                .rounded(px(5.0))
                                                .overflow_hidden()
                                                .bg(gpui_kit::linear_gradient(
                                                    135.0,
                                                    gpui_kit::linear_color_stop(
                                                        gpui_kit::Hsla::from(rgb(if pal.dark { 0x1D3557 } else { 0xC7DDFE })),
                                                        0.0,
                                                    ),
                                                    gpui_kit::linear_color_stop(
                                                        gpui_kit::Hsla::from(rgb(if pal.dark { 0x4C1D95 } else { 0xE4D4FF })),
                                                        1.0,
                                                    ),
                                                ))
                                                .p(px(3.5))
                                                .child(
                                                    div()
                                                        .size_full()
                                                        .rounded(px(3.0))
                                                        .bg(if pal.dark {
                                                            hex_alpha(0x161923, 0x8F)
                                                        } else {
                                                            hex_alpha(0xFFFFFF, 0xA2)
                                                        }),
                                                ),
                                            SurfaceMaterial::Acrylic => h_flex()
                                                .h(px(26.0))
                                                .w_full()
                                                .rounded(px(5.0))
                                                .overflow_hidden()
                                                .bg(gpui_kit::linear_gradient(
                                                    120.0,
                                                    gpui_kit::linear_color_stop(
                                                        gpui_kit::Hsla::from(rgb(if pal.dark { 0x0F4C5C } else { 0xBAE6FD })),
                                                        0.0,
                                                    ),
                                                    gpui_kit::linear_color_stop(
                                                        gpui_kit::Hsla::from(rgb(if pal.dark { 0x3B1D5E } else { 0xFBCFE8 })),
                                                        1.0,
                                                    ),
                                                ))
                                                .p(px(3.0))
                                                .gap(px(3.0))
                                                .child(
                                                    div()
                                                        .w(px(18.0))
                                                        .h_full()
                                                        .rounded(px(3.0))
                                                        .bg(if pal.dark {
                                                            hex_alpha(0x1E222D, 0x8A)
                                                        } else {
                                                            hex_alpha(0xFFFFFF, 0x99)
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .h_full()
                                                        .rounded(px(3.0))
                                                        .bg(if pal.dark {
                                                            hex_alpha(0x1E222D, 0xC6)
                                                        } else {
                                                            hex_alpha(0xFFFFFF, 0xD2)
                                                        }),
                                                ),
                                            SurfaceMaterial::Solid => h_flex()
                                                .h(px(26.0))
                                                .w_full()
                                                .rounded(px(5.0))
                                                .overflow_hidden()
                                                .bg(if pal.dark { rgb(0x0E1014) } else { rgb(0xF2F3F6) })
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .p(px(3.0))
                                                .gap(px(3.0))
                                                .child(div().w(px(16.0)).h_full().rounded(px(2.5)).bg(if pal.dark { rgb(0x1A1D25) } else { rgb(0xFFFFFF) }))
                                                .child(div().flex_1().h_full().rounded(px(2.5)).bg(if pal.dark { rgb(0x1A1D25) } else { rgb(0xFFFFFF) })),
                                            SurfaceMaterial::Warm => h_flex()
                                                .h(px(26.0))
                                                .w_full()
                                                .rounded(px(5.0))
                                                .overflow_hidden()
                                                .bg(if pal.dark { rgb(0x141210) } else { rgb(0xEFECE5) })
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .p(px(3.0))
                                                .gap(px(3.0))
                                                .child(div().w(px(16.0)).h_full().rounded(px(2.5)).bg(if pal.dark { rgb(0x23201C) } else { rgb(0xFFFDF9) }))
                                                .child(div().flex_1().h_full().rounded(px(2.5)).bg(if pal.dark { rgb(0x23201C) } else { rgb(0xFFFDF9) })),
                                        };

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
                                                h_flex()
                                                    .w_full()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(4.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.2))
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
                                                            .child(spec.label_zh),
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
                                                            .text_size(px(10.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(spec.short_tag_zh),
                                                    ),
                                            )
                                    })),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child("主题强调色"),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .children(ACCENT_PRESETS.iter().map(|spec| {
                                        let active = canonical_accent == spec.id;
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
            // 2. 完整默认文件管理器协同卡片（全量动态遍历 detected + 回退警告 + 3 字段自定义）
            .child(self.render_file_manager_card(pal, is_narrow, window, cx))
            // 3. 自定义语言包管理器 (.t3klang.json)
            .child(self.render_custom_lang_packs_card(pal, is_narrow, cx))
            // 4. 界面渲染引擎热切 + 运行模式与数据目录（修复 system.openFolder）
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
                                    .gap(px(3.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("界面渲染引擎与运行模式"),
                                            )
                                            .child(status_pill(
                                                if is_portable { pal.accent } else { pal.success },
                                                if is_portable { "便携模式" } else { "标准安装模式" },
                                                pal,
                                            )),
                                    )
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(format!(
                                        "{} · {} · 当前宿主内存 {:.1} MB",
                                        self.diag.gpu.primary_adapter_name,
                                        if self.diag.warp_env_hint_applied {
                                            "WARP 软渲染"
                                        } else {
                                            "D3D11 硬件加速"
                                        },
                                        current_working_set_mb()
                                    ))),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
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
                                    )
                                    .child(
                                        std_button("gen-goto-perf", "性能与内存治理", BTN_H_COMPACT)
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
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .text_color(pal.text_secondary)
                                            .child(format!("配置与数据目录：{data_dir}")),
                                    ),
                            )
                            .child(
                                std_button("gen-open-datadir", "打开数据目录", BTN_H_COMPACT)
                                    .ghost()
                                    .icon(t3k_btn_icon("folder-open"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.openFolder",
                                            json!({ "path": data_dir }),
                                            "已打开 Tools3000 配置与数据目录".into(),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 5. 完整三通道云端备份与加密同步工作台
            .child(self.render_cloud_backup_card(pal, is_narrow, cx))
            // 6. 隐私与数据透明 — 3 槽脱钩心跳预览卡（从 About 迁回并彻底可视化重构）
            .child(self.render_privacy_transparency_card(pal, is_narrow, cx))
            // 7. 全局免打扰排除应用列表管理（含批量添加 + 窗口拾取器）
            .child(self.render_global_exclusions_card(pal, cx))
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
            "例如 C:\\Program Files\\TotalCmd\\TOTALCMD64.EXE",
            window,
            cx,
        );
        let folder_args_inp = self.get_or_create_input(
            "fm-custom-folder-args",
            "打开目录参数，例如 \"{path}\"",
            window,
            cx,
        );
        let select_args_inp = self.get_or_create_input(
            "fm-custom-select-args",
            "选中文件参数，例如 /select,\"{path}\"",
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
                    name: (*name).to_string(),
                    installed: *id == "explorer",
                    exe_path: String::new(),
                })
                .collect()
        };
        let installed_count = entries.iter().filter(|e| e.installed).count();

        let effective_summary = if !fm_effective_name.is_empty() {
            let src_zh = match fm_effective_source.as_str() {
                "custom" => "自定义命令",
                "preset" => "指定预设",
                "auto" | "system" | "default" => "自动探测",
                "fallback" => "安全回退",
                _ => "",
            };
            if src_zh.is_empty() {
                format!("当前生效：{fm_effective_name}")
            } else {
                format!("当前生效：{fm_effective_name}（{src_zh}）")
            }
        } else if fm_mode.eq_ignore_ascii_case("custom") && !fm_custom_exe_backend.is_empty() {
            format!("当前自定义程序：{fm_custom_exe_backend}")
        } else {
            "当前模式：自动跟随系统默认文件管理器".to_string()
        };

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
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("默认文件管理器协同"),
                                    )
                                    .child(status_pill(
                                        pal.accent,
                                        format!("已探测 {installed_count}/{} 款", entries.len()),
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("用于秒搜定位文件、截图历史打开目录与全局路径跳转"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("fm-refresh-detect", "重新探测", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into(
                                            "_file_manager",
                                            "general.getFileManagerConfig",
                                            json!({ "forceRefresh": true }),
                                            cx,
                                        );
                                        this.toast_text = Some(("正在重新扫描本机已安装的文件管理器...".into(), false));
                                        cx.notify();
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
                                            "已使用当前生效的文件管理器打开测试目录".into(),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 生效状态条 + 回退警告条
            .child(
                h_flex()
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
                        h_flex()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("folder-open", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(px(12.4))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(effective_summary),
                            ),
                    )
                    .child(status_pill(
                        pal.text_muted,
                        match fm_mode.as_str() {
                            "custom" => "模式：自定义命令",
                            "preset" => "模式：指定管理器",
                            _ => "模式：跟随系统",
                        },
                        pal,
                    )),
            )
            .when(!fm_fallback_reason.is_empty(), |col| {
                col.child(
                    h_flex()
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
                                .text_size(px(12.0))
                                .text_color(pal.text_primary)
                                .child(format!("已触发安全回退：{fm_fallback_reason}")),
                        ),
                )
            })
            // 3 态浏览分段器
            .child(
                segmented_track(pal)
                    .w_full()
                    .child(
                        segmented_item("fm-tab-auto", "跟随系统自动探测", browse_tab == "auto", 26.0, pal)
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings.insert("fm_browse_tab".into(), "auto".into());
                                this.invoke_host_action_and_refresh(
                                    "general.updateFileManagerConfig",
                                    json!({ "mode": "auto" }),
                                    "已切换为跟随系统自动探测文件管理器",
                                    "general",
                                    cx,
                                );
                            })),
                    )
                    .child(
                        segmented_item(
                            "fm-tab-preset",
                            format!("已安装管理器 ({})", entries.len()),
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
                        segmented_item("fm-tab-custom", "自定义启动命令", browse_tab == "custom", 26.0, pal)
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings.insert("fm_browse_tab".into(), "custom".into());
                                cx.notify();
                            })),
                    ),
            )
            // 模式面板主体
            .child(match browse_tab.as_str() {
                "auto" => h_flex()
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
                            .text_size(px(12.2))
                            .text_color(pal.text_secondary)
                            .child("自动识别系统默认第三方文件管理器（如 Directory Opus、Files、OneCommander 等），未设置时回落至 Windows 资源管理器。"),
                    )
                    .into_any_element(),
                "custom" => v_flex()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(12.2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child("可执行程序路径 (customExePath)"),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(div().flex_1().child(Input::new(&exe_inp).cleanable(true)))
                                    .child(
                                        std_button("fm-browse-custom-exe", "浏览 EXE...", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("folder"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text =
                                                        Some(("独立预览模式无法打开本地文件选择器".into(), true));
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
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("打开目录参数 (customOpenFolderArgs)"),
                                    )
                                    .child(Input::new(&folder_args_inp).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("定位选中文件参数 (customSelectFileArgs)"),
                                    )
                                    .child(Input::new(&select_args_inp).cleanable(true)),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child("支持参数占位符："),
                                    )
                                    .child(kbd_cap("{path}", pal))
                                    .child(div().text_size(px(11.8)).text_color(pal.text_muted).child("完整路径"))
                                    .child(kbd_cap("{dir}", pal))
                                    .child(div().text_size(px(11.8)).text_color(pal.text_muted).child("父目录"))
                                    .child(kbd_cap("{name}", pal))
                                    .child(div().text_size(px(11.8)).text_color(pal.text_muted).child("文件名")),
                            )
                            .child(
                                std_button("fm-save-custom", "保存并启用自定义程序", BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("check"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let exe = exe_inp.read(cx).value().trim().to_string();
                                        if exe.is_empty() {
                                            this.toast_text =
                                                Some(("请先填写或浏览选择自定义文件管理器可执行文件 (.exe)".into(), true));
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
                                            "已保存并启用自定义文件管理器",
                                            "general",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element(),
                _ => h_flex()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(entries.into_iter().map(|entry| {
                        let active = fm_mode.eq_ignore_ascii_case("preset")
                            && fm_preset_id.eq_ignore_ascii_case(&entry.id);
                        let pid = entry.id.clone();
                        let display_name = entry.name.clone();
                        let label = if entry.installed {
                            format!("{} · 已安装", entry.name)
                        } else {
                            entry.name.clone()
                        };
                        let tip_path = if entry.exe_path.is_empty() {
                            if entry.installed {
                                format!("{}（系统已探测可用）", entry.name)
                            } else {
                                format!("{}（当前未探测到安装路径，选中后将按需探测或回退资源管理器）", entry.name)
                            }
                        } else {
                            format!("{} · 路径：{}", entry.name, entry.exe_path)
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
                                format!("已切换默认文件管理器为：{display_name}"),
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
        let export_mode = self
            .ui_strings
            .get("i18n_export_mode")
            .cloned()
            .unwrap_or_else(|| "override".to_string());
        let export_base = self
            .ui_strings
            .get("i18n_export_base")
            .cloned()
            .unwrap_or_else(|| "zh-CN".to_string());
        let active_lang = self
            .domains
            .get("general")
            .and_then(|v| v.get("language"))
            .and_then(Value::as_str)
            .unwrap_or(&self.lang)
            .to_string();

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
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(lucide_svg("globe", 15.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("自定义语言包管理器 (.t3klang.json)"),
                                    )
                                    .child(status_pill(
                                        if self.custom_lang_packs.is_empty() {
                                            pal.text_muted
                                        } else {
                                            pal.accent
                                        },
                                        format!("已安装 {} 个", self.custom_lang_packs.len()),
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("支持精校官方译文或贡献全新社区语种，导入即刻热切换生效"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("i18n-import-btn", "导入语言包", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("upload"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some(("独立预览模式无法导入本地语言包".into(), true));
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
                                std_button(
                                    "i18n-toggle-panel",
                                    if expanded { "收起管理面板" } else { "管理与导出" },
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon(if expanded {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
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
                    // 导出模板工作区
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        segmented_track(pal)
                                            .child(
                                                segmented_item(
                                                    "i18n-exp-override",
                                                    "精校官方词条",
                                                    export_mode == "override",
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings
                                                        .insert("i18n_export_mode".into(), "override".into());
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_item(
                                                    "i18n-exp-new",
                                                    "新建语言模板",
                                                    export_mode == "new-language",
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings
                                                        .insert("i18n_export_mode".into(), "new-language".into());
                                                    cx.notify();
                                                })),
                                            ),
                                    )
                                    .child(
                                        segmented_track(pal)
                                            .child(
                                                segmented_item(
                                                    "i18n-base-zh",
                                                    "基于中文",
                                                    export_base == "zh-CN",
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings
                                                        .insert("i18n_export_base".into(), "zh-CN".into());
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_item(
                                                    "i18n-base-en",
                                                    "基于英文",
                                                    export_base == "en-US",
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings
                                                        .insert("i18n_export_base".into(), "en-US".into());
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("i18n-export-btn", "导出模板", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("download"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mode = export_mode.clone();
                                                let base = export_base.clone();
                                                this.fetch_rpc_into(
                                                    "__i18n_action_res",
                                                    "i18n.exportLanguagePack",
                                                    json!({
                                                        "baseLang": base,
                                                        "mode": mode,
                                                        "uiEntries": {}
                                                    }),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("i18n-open-dir", "打开目录", BTN_H_COMPACT)
                                            .ghost()
                                            .icon(t3k_btn_icon("folder-open"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "i18n.openCustomPacksFolder",
                                                    json!({}),
                                                    "已打开自定义语言包目录".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("i18n-reload-btn", "重新扫描", BTN_H_COMPACT)
                                            .ghost()
                                            .icon(t3k_btn_icon("refresh-cw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fetch_rpc_into(
                                                    "__i18n_action_res",
                                                    "i18n.reloadCustomPacks",
                                                    json!({}),
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    // 已安装语言包列表
                    .child(if self.custom_lang_packs.is_empty() {
                        div()
                            .px(px(12.0))
                            .py(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .text_size(px(12.2))
                            .text_color(pal.text_muted)
                            .child("尚未安装自定义语言包。点击上方「导出模板」即可生成 .t3klang.json 文件开始定制，或直接导入社区分享包。")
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
                                let name = pack
                                    .get("nativeName")
                                    .or_else(|| pack.get("name"))
                                    .and_then(Value::as_str)
                                    .unwrap_or(&pid)
                                    .to_string();
                                let author = pack.get("author").and_then(Value::as_str).unwrap_or("");
                                let ver = pack.get("version").and_then(Value::as_str).unwrap_or("");
                                let entry_count = pack.get("entryCount").and_then(Value::as_u64).unwrap_or(0);
                                let is_active = !pid.is_empty() && active_lang.eq_ignore_ascii_case(&pid);
                                let pid_act = pid.clone();
                                let name_act = name.clone();
                                let pid_del = pid.clone();
                                let name_del = name.clone();

                                let mut meta_parts = vec![pid.clone()];
                                if !author.is_empty() {
                                    meta_parts.push(format!("作者 {author}"));
                                }
                                if !ver.is_empty() {
                                    meta_parts.push(format!("v{ver}"));
                                }
                                if entry_count > 0 {
                                    meta_parts.push(format!("{entry_count} 条译文"));
                                }

                                h_flex()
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
                                                h_flex()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(px(12.8))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child(name),
                                                    )
                                                    .when(is_active, |r| {
                                                        r.child(status_pill(pal.success, "当前使用中", pal))
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.8))
                                                    .text_color(pal.text_muted)
                                                    .child(meta_parts.join(" · ")),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .when(!is_active, |r| {
                                                r.child(
                                                    std_button(
                                                        SharedString::from(format!("i18n-use-{i}")),
                                                        "启用此语言包",
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.lang = pid_act.clone();
                                                        this.invoke_host_action_and_refresh(
                                                            "general.updateSettings",
                                                            json!({ "language": pid_act }),
                                                            format!("已切换界面语言为：{name_act}"),
                                                            "general",
                                                            cx,
                                                        );
                                                    })),
                                                )
                                            })
                                            .child(
                                                flat_trash_button(
                                                    SharedString::from(format!("i18n-rm-{i}")),
                                                    "卸载自定义语言包",
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_confirm_modal(
                                                        "卸载自定义语言包",
                                                        format!("确定要卸载自定义语言包「{name_del} ({pid_del})」吗？"),
                                                        "确认卸载",
                                                        true,
                                                        "i18n.removeCustomPack",
                                                        json!({ "id": pid_del }),
                                                        format!("已卸载语言包：{name_del}"),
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
        let providers: &[(&str, &str)] = &[
            ("folder", "同步盘文件夹"),
            ("webdav", "WebDAV 网盘"),
            ("s3", "S3 / R2 / OSS"),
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
            format!("最近备份时间：{last_backup_at} · 支持同步盘 / WebDAV / S3 端到端 AES-256-GCM 加密")
        } else {
            "支持本地同步盘 / WebDAV / S3·R2·OSS，端到端 AES-256-GCM 加密".into()
        };

        let saved_secret_badge = |show: bool| {
            div().when(show, |el| {
                el.child(status_pill(pal.success, "已加密保存，留空保持", pal))
            })
        };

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
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("三通道云端配置备份与加密同步"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child(status_subtitle),
                            ),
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
            // 三通道分段切换条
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
                                            this.toast_text =
                                                Some(("独立预览模式无法打开目录选择器".into(), true));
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
                                            this.toast_text =
                                                Some(("请先选择或填写本地同步盘目录".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        this.invoke_host_action(
                                            "system.openFolder",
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
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(pal.text_muted)
                                        .child("自动探测到的同步盘："),
                                )
                                .children(self.backup_detected_folders.iter().enumerate().map(|(idx, f)| {
                                    let name = f
                                        .get("label")
                                        .or_else(|| f.get("name"))
                                        .and_then(Value::as_str)
                                        .unwrap_or("同步盘");
                                    let path = f.get("path").and_then(Value::as_str).unwrap_or("").to_string();
                                    std_button(
                                        SharedString::from(format!("bak-det-{idx}")),
                                        name.to_string(),
                                        BTN_H_COMPACT,
                                    )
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
                            .child(
                                div()
                                    .text_size(px(12.2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child("WebDAV 服务器地址 (URL)"),
                            )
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
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("用户名"),
                                    )
                                    .child(Input::new(&self.backup_webdav_user_input).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(12.2))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child("应用专用凭证"),
                                            )
                                            .child(saved_secret_badge(has_webdav_pass)),
                                    )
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
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("Endpoint 端点地址"),
                                    )
                                    .child(Input::new(&self.backup_s3_endpoint_input).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .w(if is_narrow { px(260.0) } else { px(180.0) })
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("Region 区域"),
                                    )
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
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("Bucket 存储桶"),
                                    )
                                    .child(Input::new(&self.backup_s3_bucket_input).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("Prefix 对象前缀"),
                                    )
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
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("Access Key ID"),
                                    )
                                    .child(Input::new(&self.backup_s3_ak_input).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(4.0))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(12.2))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child("Secret Access Key"),
                                            )
                                            .child(saved_secret_badge(has_s3_secret)),
                                    )
                                    .child(Input::new(&self.backup_s3_sk_input).cleanable(true).mask_toggle()),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(pal.text_secondary)
                                    .child("使用 Path-Style 路径寻址（MinIO / 自建对象存储建议开启）"),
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
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(lucide_svg("archive", 14.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(px(12.6))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child("快照保留份数"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.8))
                                            .text_color(pal.text_muted)
                                            .child("超出自动滚动清理最旧快照 (1–100)"),
                                    ),
                            )
                            .child(
                                h_flex()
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
                                            .text_size(px(12.4))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(format!("{} 份", self.backup_keep_count.clamp(1, 100))),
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
                                    .child(
                                        div()
                                            .text_size(px(12.8))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("AES-256-GCM 端到端加密备份"),
                                    )
                                    .child(saved_secret_badge(self.backup_encrypt && has_enc_pass)),
                            )
                            .child(
                                h_flex()
                                    .gap(px(14.0))
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_secondary)
                                                    .child("退出自动备份"),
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
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_secondary)
                                                    .child("启用加密"),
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
                    .when(self.backup_encrypt, |col| {
                        col.child(Input::new(&self.backup_passphrase_input).cleanable(true).mask_toggle())
                    }),
            )
            // 操作按钮条（「立即备份」自动先保存草稿再触发备份）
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
                                this.fetch_rpc_into("__backup_meta", "backup.getSettings", json!({}), cx);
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
                                if !is_ipc_connected() {
                                    this.toast_text = Some(("独立预览模式无法执行云端备份".into(), true));
                                    cx.notify();
                                    return;
                                }
                                let payload = this.build_backup_payload(cx);
                                this.toast_text = Some(("正在保存草稿并执行云端快照备份...".into(), false));
                                this.fetch_rpc_into("__bak_save_then_run", "backup.saveSettings", payload, cx);
                                cx.notify();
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
            // 已拉取的云端快照列表（带 AES-256 徽章、文件大小与二次确认恢复）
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

                            h_flex()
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
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(lucide_svg("archive", 14.0).text_color(pal.text_muted))
                                        .child(
                                            div()
                                                .text_size(px(12.4))
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(title),
                                        )
                                        .when(encrypted, |r| r.child(status_pill(pal.accent, "AES-256", pal)))
                                        .when(size_bytes > 0, |r| {
                                            r.child(status_pill(pal.text_muted, format_bytes_human(size_bytes), pal))
                                        }),
                                )
                                .child(
                                    std_button(
                                        SharedString::from(format!("bak-restore-{i}")),
                                        "恢复此快照",
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let pass = this.backup_passphrase_input.read(cx).value().to_string();
                                        this.open_confirm_modal(
                                            "确认恢复云端配置快照",
                                            format!(
                                                "将使用快照「{title_cfm}」覆盖本机当前配置（快捷键、手势、短语、分屏与模块设置）。恢复前建议先备份当前状态，是否继续？"
                                            ),
                                            "确认覆盖恢复",
                                            true,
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
            "keepCount": self.backup_keep_count.clamp(1, 100),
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

    /// 可视化重构「隐私与数据透明 — 3 槽脱钩心跳预览卡」（彻底消灭原始 JSON！）
    fn render_privacy_transparency_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = &self.privacy_ping_preview;
        let telemetry_enabled = p
            .get("telemetryEnabled")
            .or_else(|| p.get("enabled"))
            .and_then(Value::as_bool)
            .or_else(|| {
                self.domains
                    .get("general")
                    .and_then(|g| g.get("anonymousTelemetry"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(true);

        // 从后端 preview 结构中兼容提取 3 个脱钩请求槽（支持 slots 数组或分字段命名）
        let slot_val = |idx: usize, keys: &[&str]| -> Option<&Value> {
            for k in keys {
                if let Some(v) = p.get(*k) {
                    return Some(v);
                }
            }
            p.get("slots").and_then(Value::as_array).and_then(|arr| arr.get(idx))
        };

        let s1 = slot_val(0, &["updateCheck", "latest", "slot1"]);
        let s2 = slot_val(1, &["envPing", "env", "environment", "slot2"]);
        let s3 = slot_val(2, &["modulePing", "mod", "modules", "slot3"]);

        let read_url = |v: Option<&Value>, fallback: &str| -> String {
            v.and_then(|o| o.get("url").or_else(|| o.get("endpoint")).and_then(Value::as_str))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(fallback)
                .to_string()
        };

        let s1_url = read_url(s1, "GET https://api.tools3000.org/v1/latest");
        let s2_url = read_url(s2, "GET https://api.tools3000.org/v1/env?ver=...&arch=x64&os=win11");
        let s3_url = read_url(s3, "GET https://api.tools3000.org/v1/mod?mods=...");

        let s2_fields: Vec<String> = s2
            .and_then(|o| o.get("params").or_else(|| o.get("fields")).and_then(Value::as_object))
            .map(|obj| {
                obj.iter()
                    .take(6)
                    .map(|(k, v)| {
                        let vs = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
                        format!("{k}={vs}")
                    })
                    .collect()
            })
            .unwrap_or_else(|| {
                vec![
                    "仅版本号".into(),
                    "CPU 架构".into(),
                    "系统大版本".into(),
                    "便携/安装态".into(),
                ]
            });

        let s3_counted = s3
            .and_then(|o| {
                o.get("alreadyCountedThisMonth")
                    .or_else(|| o.get("countedThisMonth"))
                    .or_else(|| o.get("counted"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(false);
        let s3_ready_hours = s3
            .and_then(|o| o.get("remainingHours").or_else(|| o.get("hoursRemaining")).and_then(Value::as_f64));
        let s3_status_text = if !telemetry_enabled {
            "匿名统计已关闭，本月不会发送".to_string()
        } else if s3_counted {
            "本月已完成一次匿名汇总，本周期不再重复上报".to_string()
        } else if let Some(rem) = s3_ready_hours {
            if rem > 0.05 {
                format!("72 小时稳态门限蓄积中（还需约 {rem:.1} 小时）")
            } else {
                "已达 72 小时稳态门限，仅按月汇总一次启用模块".to_string()
            }
        } else {
            "需稳定运行满 72 小时后，每月仅匿名计数一次".to_string()
        };

        let s3_mods: Vec<String> = s3
            .and_then(|o| o.get("enabledModules").or_else(|| o.get("modules")).and_then(Value::as_array))
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .take(8)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();

        let render_slot_card = |badge: &'static str,
                                title: &'static str,
                                desc: &'static str,
                                url: String,
                                chips: Vec<String>,
                                accent_col: Hsla| {
            v_flex()
                .flex_1()
                .min_w(px(210.0))
                .p(px(12.0))
                .rounded(px(R_CARD))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_hairline)
                .gap(px(7.0))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(12.8))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(title),
                        )
                        .child(status_pill(accent_col, badge, pal)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(pal.text_muted)
                        .child(desc),
                )
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(R_CHIP))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .text_size(px(11.8))
                        .font_family("Cascadia Code")
                        .text_color(pal.text_secondary)
                        .overflow_hidden()
                        .child(url),
                )
                .when(!chips.is_empty(), |c| {
                    c.child(h_flex().gap(px(4.0)).flex_wrap().children(chips.into_iter().map(|ch| {
                        div()
                            .px(px(6.5))
                            .py(px(1.5))
                            .rounded(px(R_CHIP))
                            .bg(pal.control_track)
                            .text_size(px(11.8))
                            .text_color(pal.text_secondary)
                            .child(ch)
                    })))
                })
        };

        let redlines: &[&str] = &[
            "零设备 ID / 硬件序列号",
            "零剪贴板与屏幕截图内容",
            "零搜索关键词与本地文件名",
            "零第三方追踪 SDK 与 Cookie",
            "3 槽物理脱钩不可交叉关联",
            "100% 开源可审计且可随时关闭",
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
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(lucide_svg("shield", 15.0).text_color(pal.success))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("隐私与数据透明 · 3 槽脱钩心跳预览"),
                                    )
                                    .child(status_pill(
                                        if telemetry_enabled { pal.success } else { pal.text_muted },
                                        if telemetry_enabled { "匿名统计开启" } else { "仅本地离线运行" },
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("全部对外网络载荷完全透明公开，3 条无状态短请求彼此隔离，无法追踪任何个人身份"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("priv-refresh", "刷新预览", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into(
                                            "_privacy_ping",
                                            "general.getPrivacyPingPreview",
                                            json!({}),
                                            cx,
                                        );
                                        this.toast_text = Some(("已刷新 3 槽脱钩心跳透明预览".into(), false));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("priv-open-stats", "查看公开实时统计", BTN_H_COMPACT)
                                    .ghost()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.openUrl",
                                            json!({ "url": "https://tools3000.org/stats.html" }),
                                            "已在浏览器打开公开实时统计看板".into(),
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 3 槽脱钩透明卡片
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(render_slot_card(
                        "Slot 1",
                        "版本更新检查 (/v1/latest)",
                        "仅拉取公开发行版本号与校验信息，不携带任何用户配置或标识。",
                        s1_url,
                        vec!["只读拉取".into(), "零个人字段".into()],
                        pal.accent,
                    ))
                    .child(render_slot_card(
                        "Slot 2",
                        "运行环境脉搏 (/v1/env)",
                        "仅上报粗粒度系统版本与架构分布，用于决策 x64/ARM64 与 Win10/11 兼容重心。",
                        s2_url,
                        s2_fields,
                        pal.success,
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(210.0))
                            .p(px(12.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(7.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(12.8))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("模块洞察 (/v1/mod)"),
                                    )
                                    .child(status_pill(
                                        if s3_counted { pal.success } else { pal.warning },
                                        if s3_counted { "本月已计" } else { "Slot 3" },
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child(s3_status_text),
                            )
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(R_CHIP))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .text_size(px(11.8))
                                    .font_family("Cascadia Code")
                                    .text_color(pal.text_secondary)
                                    .overflow_hidden()
                                    .child(s3_url),
                            )
                            .when(!s3_mods.is_empty(), |c| {
                                c.child(h_flex().gap(px(4.0)).flex_wrap().children(s3_mods.into_iter().map(|m| {
                                    div()
                                        .px(px(6.5))
                                        .py(px(1.5))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .text_size(px(11.8))
                                        .text_color(pal.text_secondary)
                                        .child(m)
                                })))
                            }),
                    ),
            )
            // 6 条隐私红线芯片条
            .child(
                h_flex()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(redlines.iter().map(|line| {
                        h_flex()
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
                                    .text_size(px(11.8))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(*line),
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
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("全局免打扰排除应用名单"),
                                    )
                                    .child(status_pill(
                                        pal.text_muted,
                                        format!("{} 个进程", self.global_exclusions.len()),
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("当以下进程位于前台时，自动静默全局热键与输入钩子（支持逗号 / 分号批量添加）"),
                            ),
                    )
                    .child(
                        std_button("pick-global-excl", "从运行窗口 / 预设拾取", BTN_H_COMPACT)
                            .outline()
                            .icon(t3k_btn_icon("app-window"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_window_picker_modal(
                                    "global_excl",
                                    "选择全局免打扰排除进程",
                                    cx,
                                );
                            })),
                    ),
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
                                let raw = this.global_excl_input.read(cx).value().to_string();
                                let tokens: Vec<String> = raw
                                    .split(|c| c == ',' || c == ';' || c == '，' || c == '；' || c == '\n')
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(String::from)
                                    .collect();
                                if tokens.is_empty() {
                                    this.toast_text =
                                        Some(("请先输入要排除的进程名（支持逗号/分号批量输入，如 cs2.exe, valorant.exe）".into(), true));
                                    cx.notify();
                                    return;
                                }
                                let mut added = 0usize;
                                for proc_name in tokens {
                                    if !this.global_exclusions.iter().any(|p| p.eq_ignore_ascii_case(&proc_name)) {
                                        this.global_exclusions.push(proc_name);
                                        added += 1;
                                    }
                                }
                                let next_list = this.global_exclusions.clone();
                                this.global_excl_input.update(cx, |s, cx| s.set_value("", window, cx));
                                this.invoke_host_action(
                                    "hotkey.setGlobalExclusions",
                                    json!({ "apps": next_list }),
                                    if added > 0 {
                                        format!("已批量新增 {added} 个全局排除进程")
                                    } else {
                                        "所输入进程已在全局排除名单中".into()
                                    },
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
                    .child("暂无全局排除进程，可手动输入或点击右上角从运行窗口 / 22 款常用软件预设中一键点选。")
                    .into_any_element()
            } else {
                h_flex()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(self.global_exclusions.iter().enumerate().map(|(i, proc_name)| {
                        let p_rm = proc_name.clone();
                        h_flex()
                            .h(px(26.0))
                            .px(px(9.0))
                            .rounded(px(R_CHIP))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_family("Cascadia Code")
                                    .text_color(pal.text_primary)
                                    .child(proc_name.clone()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("rm-gexcl-{i}")))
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
                                            format!("已移出全局排除名单：{p_rm}"),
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
            "搜索模块名称、功能描述、权限或扩展 ID...",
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
                spec.name_zh,
                spec.desc_zh,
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
                    "外部加载的第三方扩展模块",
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
        let ql_adapters: &[(&str, &str)] = &[
            ("totalCommander", "Total Commander"),
            ("coodesker", "酷呆桌面 (Coodesker)"),
            ("oneCommander", "OneCommander"),
            ("arke", "Arke"),
        ];

        let mut domains: Vec<(&'static str, &'static str)> = vec![
            ("capture", "效率捕捉与识字"),
            ("input", "输入、手势与窗口掌控"),
            ("files", "全盘检索与文件增强"),
            ("present", "演示呈现与远程护航"),
        ];
        if all_rows.iter().any(|r| r.is_external) {
            domains.push(("external", "外部扩展"));
        }

        let mut root = v_flex()
            .gap(px(14.0))
            // 顶部实时搜索 + 3 态真实计数筛选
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
                            .max_w(px(360.0))
                            .gap(px(6.0))
                            .items_center()
                            .child(div().flex_1().child(Input::new(&search_inp).cleanable(true))),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item(
                                            "plg-flt-all",
                                            format!("全部 ({total_count})"),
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
                                            format!("已启用 ({enabled_count})"),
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
                                            format!("已停用 ({disabled_count})"),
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
                                std_button("plg-refresh", "刷新目录", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_domain_for_page("plugins", cx);
                                        this.toast_text = Some(("已重新拉取模块与扩展运行状态".into(), false));
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // 待重启提示条
            .when(any_pending_restart, |col| {
                col.child(
                    h_flex()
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
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(lucide_svg("circle-alert", 15.0).text_color(pal.warning))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child("部分底层模块启停变更将在重启 Tools3000 后完全释放或挂载。"),
                                ),
                        )
                        .child(
                            std_button("plg-restart-now", "立即重启 Tools3000", BTN_H_COMPACT)
                                .primary()
                                .icon(t3k_btn_icon("power"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "app.restart",
                                        json!({}),
                                        "正在重启 Tools3000 以应用模块变更...".into(),
                                        cx,
                                    );
                                })),
                        ),
                )
            });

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
                })
                .collect();
            if rows.is_empty() {
                continue;
            }
            matched_any = true;

            root = root
                .child(section_heading(format!("{dom_title} ({})", rows.len()), pal))
                .child(
                    elevated_card(pal)
                        .overflow_hidden()
                        .children(rows.into_iter().enumerate().map(|(idx, row)| {
                            let norm_id = row.norm_id.clone();
                            let rpc_id = row.rpc_id.clone();
                            let name_for_toast = row.name.clone();
                            let meta_key = format!("plg_meta:{}", row.norm_id);
                            let meta_open = self.ui_flags.get(&meta_key).copied().unwrap_or(false);
                            let has_meta = !row.file_name.is_empty()
                                || !row.version.is_empty()
                                || !row.abi_version.is_empty()
                                || !row.capabilities.is_empty()
                                || !row.permissions.is_empty()
                                || row.is_external;

                            let (st_label, st_col) = match row.state {
                                "running" => ("运行中", pal.success),
                                "pendingRestart" => ("待重启生效", pal.warning),
                                "failed" => ("加载失败", pal.danger),
                                "unavailable" => ("当前不可用", pal.text_muted),
                                _ => ("已停用", pal.text_muted),
                            };
                            let switch_disabled = row.state == "unavailable";

                            v_flex()
                                .w_full()
                                .px(px(16.0))
                                .py(px(12.0))
                                .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                .gap(px(9.0))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(12.0))
                                                .items_center()
                                                .child(mono_nav_icon(row.icon, row.enabled, pal, 28.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(3.0))
                                                        .child(
                                                            h_flex()
                                                                .gap(px(7.0))
                                                                .items_center()
                                                                .flex_wrap()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(13.2))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .child(row.name.clone()),
                                                                )
                                                                .child(status_pill(st_col, st_label, pal))
                                                                .when(row.is_external, |r| {
                                                                    r.child(status_pill(pal.accent, "外部扩展", pal))
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .text_color(pal.text_muted)
                                                                .child(row.desc.clone()),
                                                        )
                                                        .when(!row.related_pages.is_empty(), |col| {
                                                            col.child(
                                                                h_flex()
                                                                    .pt(px(2.0))
                                                                    .gap(px(5.0))
                                                                    .flex_wrap()
                                                                    .items_center()
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(11.8))
                                                                            .text_color(pal.text_muted)
                                                                            .child("关联页面："),
                                                                    )
                                                                    .children(row.related_pages.iter().map(
                                                                        |(sub_pid, sub_lbl)| {
                                                                            let target_pid = (*sub_pid).to_string();
                                                                            h_flex()
                                                                                .id(SharedString::from(format!(
                                                                                    "plg-rel-{}-{}",
                                                                                    row.norm_id, sub_pid
                                                                                )))
                                                                                .px(px(7.0))
                                                                                .py(px(1.5))
                                                                                .rounded(px(R_CHIP))
                                                                                .bg(pal.surface_elevated)
                                                                                .border_1()
                                                                                .border_color(pal.border_hairline)
                                                                                .gap(px(3.0))
                                                                                .items_center()
                                                                                .cursor_pointer()
                                                                                .hover(move |s| {
                                                                                    s.border_color(pal.accent)
                                                                                        .text_color(pal.accent_text)
                                                                                })
                                                                                .text_size(px(11.8))
                                                                                .text_color(pal.text_secondary)
                                                                                .child(*sub_lbl)
                                                                                .child(
                                                                                    lucide_svg("arrow-up-right", 10.5)
                                                                                        .text_color(pal.text_muted),
                                                                                )
                                                                                .on_click(cx.listener(
                                                                                    move |this, _, _, cx| {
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
                                            h_flex()
                                                .gap(px(6.0))
                                                .items_center()
                                                .when_some(row.page_id, |r, pid| {
                                                    r.child(
                                                        std_button(
                                                            SharedString::from(format!("plg-go-{}", row.norm_id)),
                                                            "进入设置",
                                                            BTN_H_COMPACT,
                                                        )
                                                        .ghost()
                                                        .icon(t3k_btn_icon("chevron-right"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.navigate(pid, None, cx);
                                                        })),
                                                    )
                                                })
                                                .when(has_meta, |r| {
                                                    let mk = meta_key.clone();
                                                    r.child(
                                                        std_button(
                                                            SharedString::from(format!("plg-meta-btn-{}", row.norm_id)),
                                                            if meta_open { "收起详情" } else { "元数据" },
                                                            BTN_H_COMPACT,
                                                        )
                                                        .ghost()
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
                                                                    format!("已启用「{name_for_toast}」模块")
                                                                } else {
                                                                    format!("已停用「{name_for_toast}」模块")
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
                                        h_flex()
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
                                                    .text_size(px(12.0))
                                                    .text_color(pal.danger)
                                                    .child(format!("模块异常诊断：{}", row.error_msg)),
                                            ),
                                    )
                                })
                                // QuickLook 真实 4 枚第三方文件管理器适配芯片
                                .when(row.norm_id == "quick_look", |col| {
                                    col.child(
                                        h_flex()
                                            .pl(px(42.0))
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child("第三方文件管理器适配："),
                                            )
                                            .children(ql_adapters.iter().map(|(k, lbl)| {
                                                let on = self
                                                    .quicklook_adapters
                                                    .get(*k)
                                                    .and_then(Value::as_bool)
                                                    .unwrap_or(true);
                                                let k_str = (*k).to_string();
                                                let lbl_str = (*lbl).to_string();
                                                selectable_chip(
                                                    SharedString::from(format!("ql-ad-{k}")),
                                                    *lbl,
                                                    on,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let next_val = !on;
                                                    if let Some(obj) = this.quicklook_adapters.as_object_mut() {
                                                        obj.insert(k_str.clone(), json!(next_val));
                                                    } else {
                                                        this.quicklook_adapters = json!({ k_str.clone(): next_val });
                                                    }
                                                    this.invoke_host_action_and_refresh(
                                                        "quicklook.updateSettings",
                                                        json!({ "adapters": { k_str.clone(): next_val } }),
                                                        format!(
                                                            "{} QuickLook 适配：{lbl_str}",
                                                            if next_val { "已启用" } else { "已关闭" }
                                                        ),
                                                        "plugins",
                                                        cx,
                                                    );
                                                }))
                                            })),
                                    )
                                })
                                // 可折叠技术元数据与权限抽屉
                                .when(meta_open && has_meta, |col| {
                                    let mut kv_chips: Vec<String> = Vec::new();
                                    kv_chips.push(format!("ID: {}", row.rpc_id));
                                    if !row.file_name.is_empty() {
                                        kv_chips.push(format!("文件: {}", row.file_name));
                                    }
                                    if !row.version.is_empty() {
                                        kv_chips.push(format!("版本: {}", row.version));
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
                                                h_flex()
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
                                                            .text_size(px(11.8))
                                                            .font_family("Cascadia Code")
                                                            .text_color(pal.text_secondary)
                                                            .child(kv)
                                                    })),
                                            )
                                            .when(!row.capabilities.is_empty(), |box_c| {
                                                box_c.child(
                                                    h_flex()
                                                        .gap(px(5.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(px(11.8))
                                                                .text_color(pal.text_muted)
                                                                .child("提供能力："),
                                                        )
                                                        .children(row.capabilities.iter().map(|cap| {
                                                            status_pill(pal.accent, cap.clone(), pal)
                                                        })),
                                                )
                                            })
                                            .when(!row.permissions.is_empty(), |box_c| {
                                                box_c.child(
                                                    h_flex()
                                                        .gap(px(5.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(px(11.8))
                                                                .text_color(pal.text_muted)
                                                                .child("声明权限："),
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
                            .text_size(px(12.8))
                            .text_color(pal.text_muted)
                            .child("未找到符合筛选条件的功能模块或扩展"),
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
            "搜索中文功能名、快捷键组合（如 Alt+Q）或英文键名...",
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
                let conflict = item.get("conflict").and_then(Value::as_bool).unwrap_or(false)
                    || self.hotkey_conflicts.contains_key(&raw_name);
                let conflict_type = item
                    .get("conflictType")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let conflict_internal = conflict && conflict_type.eq_ignore_ascii_case("internal");
                let conflict_with = item
                    .get("conflictWith")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .or_else(|| self.hotkey_conflicts.get(&raw_name).cloned())
                    .unwrap_or_default();
                let armed = item.get("armed").and_then(Value::as_bool).unwrap_or(true);
                let session_only_flag = item.get("sessionOnly").and_then(Value::as_bool).unwrap_or(false);
                let session_only = !shortcut.is_empty() && !conflict && (!armed || session_only_flag);
                let display_name = resolve_hotkey_display_name(&raw_name, true);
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
            ("all", format!("全部 ({})", cnt_all_global + cnt_contextual), pal.accent),
            ("active", format!("生效中 ({cnt_active})"), pal.success),
            ("session_only", format!("仅会话生效 ({cnt_session})"), pal.warning),
            ("conflict_internal", format!("内部冲突 ({cnt_conf_int})"), pal.danger),
            ("conflict_external", format!("外部冲突 ({cnt_conf_ext})"), pal.danger),
            ("unbound", format!("未绑定 ({cnt_unbound})"), pal.text_muted),
            ("contextual", format!("功能内快捷键 ({cnt_contextual})"), pal.accent),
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
                h_flex()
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
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button("hk-reload-btn", "重新检测冲突", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_domain_for_page("hotkeys", cx);
                                        this.toast_text = Some(("已重新扫描全部全局热键注册状态".into(), false));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("hk-open-gexcl-pick", "全局排除拾取器", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("app-window"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_window_picker_modal(
                                            "global_excl",
                                            "选择全局热键免打扰进程",
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 2. 7 维可点击健康统计筛选胶囊条
            .child(
                h_flex()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(health_pills.into_iter().map(|(fid, lbl, dot_col)| {
                        let active = health_filter == fid;
                        let next_f = fid.to_string();
                        h_flex()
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
                                    .text_size(px(12.0))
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

        // 3. 7 域快速跳转分段条（非纯功能内筛选态显示）
        if health_filter != "contextual" {
            root = root.child(
                h_flex()
                    .gap(px(5.0))
                    .flex_wrap()
                    .child(
                        selectable_chip(
                            "hk-dom-all",
                            "全部 7 域",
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
                            spec.title_zh,
                            active,
                            pal,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.hotkey_filter_domain = dk;
                            cx.notify();
                        }))
                    })),
            );

            // 4. 7 域有序分组全局热键卡片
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
                        h_flex()
                            .pt(px(4.0))
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg(dom_icon, 13.5).text_color(pal.text_muted))
                            .child(
                                div()
                                    .text_size(px(12.2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(format!("{} ({})", dom_spec.title_zh, rows.len())),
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
                                let excl_count = self
                                    .per_hotkey_exclusions
                                    .get(&raw_name)
                                    .map(Vec::len)
                                    .unwrap_or(0);
                                let supports_excl = hotkey_supports_app_exclusion(&raw_name) || excl_count > 0;

                                h_flex()
                                    .w_full()
                                    .min_h(px(48.0))
                                    .px(px(16.0))
                                    .py(px(10.0))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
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
                                                h_flex()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(px(13.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(row.display_name.clone()),
                                                    )
                                                    .when(row.session_only, |r| {
                                                        r.child(status_pill(pal.warning, "仅会话生效", pal))
                                                    })
                                                    .when(row.conflict, |r| {
                                                        r.child(status_pill(
                                                            pal.danger,
                                                            if row.conflict_internal {
                                                                "内部冲突"
                                                            } else {
                                                                "外部占用"
                                                            },
                                                            pal,
                                                        ))
                                                    }),
                                            )
                                            .when(row.conflict && !row.conflict_with.is_empty(), |c| {
                                                c.child(
                                                    div()
                                                        .text_size(px(11.8))
                                                        .text_color(pal.danger)
                                                        .child(format!("冲突对象：{}", row.conflict_with)),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .when(supports_excl, |r| {
                                                let lbl = if excl_count > 0 {
                                                    format!("避让应用 ({excl_count})")
                                                } else {
                                                    "避让应用".to_string()
                                                };
                                                r.child(
                                                    std_button(
                                                        SharedString::from(format!("hk-excl-{raw_name}")),
                                                        lbl,
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .icon(t3k_btn_icon("shield"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.open_hotkey_exclusion_modal(excl_name.clone(), cx);
                                                    })),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("hk-rec-{raw_name}")))
                                                    .h(px(28.0))
                                                    .min_w(px(124.0))
                                                    .px(px(10.0))
                                                    .rounded(px(R_CONTROL))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .bg(if is_recording {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.surface_elevated
                                                    })
                                                    .border_1()
                                                    .border_color(if is_recording {
                                                        pal.accent
                                                    } else if row.conflict {
                                                        pal.danger
                                                    } else {
                                                        pal.border_subtle
                                                    })
                                                    .hover(move |s| s.border_color(pal.accent))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if is_recording {
                                                            this.cancel_hotkey_recording(cx);
                                                        } else {
                                                            this.begin_hotkey_recording(rec_name.clone(), cx);
                                                        }
                                                    }))
                                                    .child(if is_recording {
                                                        div()
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.accent_text)
                                                            .child("请按下组合键...")
                                                            .into_any_element()
                                                    } else if row.shortcut.is_empty() {
                                                        div()
                                                            .text_size(px(12.0))
                                                            .text_color(pal.text_muted)
                                                            .child("未绑定 · 点击录制")
                                                            .into_any_element()
                                                    } else {
                                                        kbd_combo(&row.shortcut, pal).into_any_element()
                                                    }),
                                            )
                                            .when(!row.shortcut.is_empty(), |r| {
                                                r.child(
                                                    flat_trash_button(
                                                        SharedString::from(format!("hk-clr-{raw_name}")),
                                                        "清空此快捷键",
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "hotkey.update",
                                                            json!({ "name": clr_name, "shortcut": "" }),
                                                            "已清空该快捷键绑定",
                                                            "hotkeys",
                                                            cx,
                                                        );
                                                    })),
                                                )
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
                                .text_size(px(12.6))
                                .text_color(pal.text_muted)
                                .child("当前筛选条件下暂无匹配的全局快捷键"),
                        ),
                );
            }
        }

        // 5. 独立新增卡片：功能内上下文快捷键 (7 项)
        if show_contextual {
            root = root.child(self.render_contextual_hotkeys_card(pal, &query, cx));
        }

        // 6. 折叠式全局免打扰排除应用名单
        root.child(
            elevated_card(pal)
                .p(px(14.0))
                .gap(px(10.0))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(lucide_svg("shield", 14.5).text_color(pal.text_secondary))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("全局免打扰排除应用名单 ({})", self.global_exclusions.len())),
                                ),
                        )
                        .child(
                            std_button(
                                "hk-toggle-gexcl",
                                if self.hotkey_exclusions_open { "收起名单" } else { "展开编辑" },
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .icon(t3k_btn_icon(if self.hotkey_exclusions_open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.hotkey_exclusions_open = !this.hotkey_exclusions_open;
                                cx.notify();
                            })),
                        ),
                )
                .when(self.hotkey_exclusions_open, |col| {
                    col.child(self.render_global_exclusions_card(pal, cx))
                }),
        )
    }

    /// 独立渲染 7 项功能内上下文快捷键（截图选区 5 动作 + 历史选区轮换 + 秒搜快速预览）
    fn render_contextual_hotkeys_card(
        &self,
        pal: GpuiPalette,
        query: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        struct InlineCtxKey {
            setting_id: &'static str,
            title: &'static str,
            desc: &'static str,
            badge: &'static str,
        }

        let inline_specs: &[InlineCtxKey] = &[
            InlineCtxKey {
                setting_id: "cap-sc-pin",
                title: "截图选区内 · 贴图置顶",
                desc: "在拉起截图框选状态中直接将选区生成桌面置顶贴图",
                badge: "截图选区",
            },
            InlineCtxKey {
                setting_id: "cap-sc-ocr",
                title: "截图选区内 · 离线 OCR 识字",
                desc: "在截图选区中一键拉起离线文本识别并复制结果",
                badge: "截图选区",
            },
            InlineCtxKey {
                setting_id: "cap-sc-translate",
                title: "截图选区内 · 划区翻译",
                desc: "在截图选区中对选中文字实时进行双语对照翻译",
                badge: "截图选区",
            },
            InlineCtxKey {
                setting_id: "cap-sc-qrcode",
                title: "截图选区内 · 二维码识别",
                desc: "直接解码截图选区内的二维码 / 条码内容",
                badge: "截图选区",
            },
            InlineCtxKey {
                setting_id: "cap-sc-scroll",
                title: "截图选区内 · 滚动长截图",
                desc: "在截图选区中直接切入自动滚动长图拼接模式",
                badge: "截图选区",
            },
        ];

        let reg_history_opts: &[(&str, &str)] = &[
            ("Tab", "Tab"),
            ("R", "R"),
            ("`", "` (反引号)"),
            ("PageUp", "PageUp"),
            ("disabled", "禁用"),
        ];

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
            let (cur, dft) = cur_setting_str(spec.setting_id);
            if !matches_query(spec.title, spec.desc, &cur) {
                continue;
            }
            let target_key = format!("setting:{}", spec.setting_id);
            let is_rec = self.inline_hotkey_target.as_deref() == Some(target_key.as_str());
            let sid = spec.setting_id;
            let dft_reset = dft.clone();
            let modified = !dft.is_empty() && cur != dft;
            let idx = rows.len();

            rows.push(
                h_flex()
                    .w_full()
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
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(spec.title),
                                    )
                                    .child(status_pill(pal.accent, spec.badge, pal)),
                            )
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(spec.desc)),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .id(SharedString::from(format!("ctx-hk-{sid}")))
                                    .h(px(28.0))
                                    .min_w(px(110.0))
                                    .px(px(10.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if is_rec { pal.accent_soft } else { pal.surface_elevated })
                                    .border_1()
                                    .border_color(if is_rec { pal.accent } else { pal.border_subtle })
                                    .hover(move |s| s.border_color(pal.accent))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if is_rec {
                                            this.cancel_hotkey_recording(cx);
                                        } else {
                                            this.begin_inline_hotkey_recording(target_key.clone(), true, cx);
                                        }
                                    }))
                                    .child(if is_rec {
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child("请按单键或组合键...")
                                            .into_any_element()
                                    } else if cur.is_empty() {
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child("未设置")
                                            .into_any_element()
                                    } else {
                                        kbd_combo(&cur, pal).into_any_element()
                                    }),
                            )
                            .when(modified, |r| {
                                r.child(
                                    std_button(
                                        SharedString::from(format!("ctx-rst-{sid}")),
                                        "恢复默认",
                                        BTN_H_COMPACT,
                                    )
                                    .ghost()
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

        // 第 6 项：历史选区轮换键 (cap-reg-key)
        if matches_query("截图选区内 · 历史选区轮换键", "快速循环调用最近保存的截图选区几何范围", &reg_cur) {
            let idx = rows.len();
            rows.push(
                h_flex()
                    .w_full()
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
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("截图选区内 · 历史选区轮换键"),
                                    )
                                    .child(status_pill(pal.accent, "截图选区", pal)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("在拉起截图遮罩时按此键快速循环切换历史保存的选区范围"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(5.0))
                            .flex_wrap()
                            .children(reg_history_opts.iter().map(|(val, lbl)| {
                                let active = reg_cur.eq_ignore_ascii_case(val);
                                let next_v = (*val).to_string();
                                selectable_chip(
                                    SharedString::from(format!("ctx-reg-{val}")),
                                    *lbl,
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

        // 第 7 项：搜索窗口内快速预览键 (srch-preview-sc)
        if matches_query(
            "搜索窗口内 · 快速预览键 (QuickLook)",
            "在全局搜索结果列表选中条目时快速唤起悬浮预览",
            &srch_prev_cur,
        ) {
            let idx = rows.len();
            let modified = !srch_prev_dft.is_empty() && srch_prev_cur != srch_prev_dft;
            rows.push(
                h_flex()
                    .w_full()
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
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("搜索窗口内 · 快速预览键 (QuickLook)"),
                                    )
                                    .child(status_pill(pal.success, "全局搜索", pal)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("在秒搜窗口选中文件时即时预览；保留键提醒：请勿绑定 Enter / Esc / 方向键"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .id("ctx-hk-srch-preview")
                                    .h(px(28.0))
                                    .min_w(px(110.0))
                                    .px(px(10.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if srch_recording {
                                        pal.accent_soft
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border_1()
                                    .border_color(if srch_recording {
                                        pal.accent
                                    } else {
                                        pal.border_subtle
                                    })
                                    .hover(move |s| s.border_color(pal.accent))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if srch_recording {
                                            this.cancel_hotkey_recording(cx);
                                        } else {
                                            this.begin_inline_hotkey_recording(srch_target.clone(), true, cx);
                                        }
                                    }))
                                    .child(if srch_recording {
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child("请按下快捷键...")
                                            .into_any_element()
                                    } else if srch_prev_cur.is_empty() {
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child("未设置")
                                            .into_any_element()
                                    } else {
                                        kbd_combo(&srch_prev_cur, pal).into_any_element()
                                    }),
                            )
                            .when(modified, |r| {
                                r.child(
                                    std_button("ctx-rst-srch-preview", "恢复默认", BTN_H_COMPACT)
                                        .ghost()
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

        v_flex()
            .gap(px(8.0))
            .child(
                h_flex()
                    .pt(px(4.0))
                    .gap(px(6.0))
                    .items_center()
                    .child(lucide_svg("keyboard", 13.5).text_color(pal.text_muted))
                    .child(
                        div()
                            .text_size(px(12.2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child(format!("功能内上下文快捷键 ({} / 7)", rows.len())),
                    ),
            )
            .child(if rows.is_empty() {
                elevated_card(pal)
                    .p(px(18.0))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(12.2))
                            .text_color(pal.text_muted)
                            .child("未匹配到功能内上下文快捷键"),
                    )
                    .into_any_element()
            } else {
                elevated_card(pal)
                    .overflow_hidden()
                    .children(rows)
                    .into_any_element()
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 动作流与超级面板工作台 (workflows)
    // ═══════════════════════════════════════════════════════════════════════════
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
                                .child(
                                    div()
                                        .text_size(px(14.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("多模态动作流引擎 & 上下文超级面板"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(pal.text_muted)
                                        .child("自由编排「输入源 -> 清洗/OCR/翻译 -> 原位替换/剪贴板/入待办」，支持快捷键与超级面板一键复用"),
                                ),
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
            .when(self.wf_create_open, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("编排新的自定义动作流"),
                        )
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
                                        .child(
                                            div()
                                                .w(px(64.0))
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child("1. 输入源"),
                                        )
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
                                        .child(
                                            div()
                                                .w(px(64.0))
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child("2. 处理步"),
                                        )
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
                                        .child(
                                            div()
                                                .w(px(64.0))
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child("3. 输出端"),
                                        )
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
                                            let unix_ms = SystemTime::now()
                                                .duration_since(UNIX_EPOCH)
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
            .child(section_heading(format!("已注册动作流 ({})", items.len()), pal))
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .children(items.into_iter().enumerate().map(|(idx, wf)| {
                        let id = wf.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let name = wf.get("name").and_then(Value::as_str).unwrap_or("未命名动作流").to_string();
                        let desc = wf.get("description").and_then(Value::as_str).unwrap_or("").to_string();
                        let enabled = wf.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                        let is_builtin = wf
                            .get("builtinPreset")
                            .and_then(Value::as_bool)
                            .unwrap_or(id.starts_with("preset."));
                        let inp_tok = wf
                            .get("input")
                            .or_else(|| wf.get("inputSource"))
                            .and_then(Value::as_str)
                            .unwrap_or("selected_text");
                        let out_tok = wf
                            .get("output")
                            .or_else(|| wf.get("outputAction"))
                            .and_then(Value::as_str)
                            .unwrap_or("copy_clipboard");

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
                                                    .py(px(1.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .text_size(px(11.8))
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
    // 5. 按键统计工作台 (stats) — 自然日零补齐 + GPUI 原生平滑面积曲线 + 持久化键盘规格 + 火焰峰值
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_stats_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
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
        let mouse_px_rounded = agg.mouse_distance_px.round().max(0.0) as u64;
        let mouse_dist_tip = format!(
            "累计移动 {} 像素（按 96 DPI 折合 {:.2} 米 · 滚轮 {} 次）",
            format_thousands(mouse_px_rounded),
            mouse_meters,
            format_thousands(agg.scrolls),
        );
        let total_vk_hits: u64 = agg.vk_counts.values().copied().sum();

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

        // 严格补齐自然日/月零敲击断层，日均按真实自然天数计算
        let (trend_points, natural_days) =
            build_trend_series_calendar_filled(&self.stats_history, &self.stats_today, self.stats_range);
        let trend_total: u64 = trend_points.iter().map(|p| p.keys).sum();
        let denom_days = natural_days.max(1);
        let trend_avg: u64 = (trend_total + denom_days / 2) / denom_days;
        let trend_peak: u64 = trend_points.iter().map(|p| p.keys).max().unwrap_or(0);
        let trend_title = match self.stats_range {
            "year" => "本年 12 个月敲击趋势",
            "month" => "本月每日敲击趋势",
            _ => "近 7 个自然日敲击趋势",
        };

        v_flex()
            .gap(px(14.0))
            // 1. 顶栏操作：周期分段器 + 刷新 + 正式二次确认弹窗清空今日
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
                                        this.fetch_domain_for_page("stats", cx);
                                        this.toast_text = Some(("已刷新按键与鼠标统计数据".into(), false));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("stats-clear-today", "清空今日", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_confirm_modal(
                                            "清空今日按键与鼠标统计",
                                            "确认要清空今日记录的全部键盘敲击、鼠标点击、滚轮与移动距离吗？此前历史日期的统计数据不会被删除。",
                                            "确认清空今日",
                                            true,
                                            "stats.clearToday",
                                            json!({}),
                                            "已清空今日敲击与鼠标统计数据",
                                            "stats",
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 2. 4 张 KPI 概览卡（鼠标移动距离附精确像素 Tooltip）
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
                    .child(
                        div()
                            .id("stats-kpi-mouse-dist")
                            .flex_1()
                            .min_w(px(124.0))
                            .flex()
                            .cursor_pointer()
                            .tooltip(move |w, cx| Tooltip::new(mouse_dist_tip.clone()).build(w, cx))
                            .child(metric_tile(
                                "鼠标移动距离",
                                format!("{mouse_meters:.1} m"),
                                Some(format!(
                                    "{} px · 滚轮 {} 次",
                                    format_compact_axis(mouse_px_rounded),
                                    format_thousands(agg.scrolls)
                                )),
                                false,
                                pal,
                            )),
                    ),
            )
            // 3. 高保真物理机械键盘热力图（持久化 104/87/60 规格 + 原生矢量火焰峰值标记）
            .child(self.render_keyboard_heatmap_card(&agg.vk_counts, total_vk_hits, pal, is_narrow, cx))
            // 4. GPUI 原生 Fritsch-Carlson 平滑面积曲线趋势图 + Top 10 排行
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(12.0))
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
                                            .text_size(px(11.8))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(format!(
                                                "总计 {} · 日均 {} ({denom_days}天) · 峰值 {}",
                                                format_thousands(trend_total),
                                                format_thousands(trend_avg),
                                                format_thousands(trend_peak),
                                            )),
                                    ),
                            )
                            .child(render_smooth_area_chart(&trend_points, trend_peak, pal)),
                    )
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
                                            .text_size(px(11.8))
                                            .text_color(pal.text_muted)
                                            .child(format!(
                                                "{} 键有记录",
                                                agg.vk_counts.values().filter(|&&c| c > 0).count()
                                            )),
                                    ),
                            )
                            .child(if top_keys.is_empty() {
                                div()
                                    .h(px(184.0))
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
                                                    .w(px(24.0))
                                                    .text_size(px(11.8))
                                                    .font_weight(if is_top3 {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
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
                                                    .h(px(6.5))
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
                                                    .w(px(92.0))
                                                    .text_right()
                                                    .text_size(px(11.8))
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

        let (unit_px, gap_px, key_h, cluster_gap, section_gap) = match (layout, is_narrow) {
            ("104", false) => (29.5f32, 2.5f32, 29.0f32, 8.0f32, 7.0f32),
            ("104", true) => (23.0f32, 2.0f32, 24.0f32, 6.0f32, 5.0f32),
            ("87", false) => (34.0f32, 3.0f32, 33.0f32, 10.0f32, 8.0f32),
            ("87", true) => (27.0f32, 2.2f32, 27.0f32, 7.0f32, 6.0f32),
            (_, false) => (38.5f32, 3.5f32, 37.0f32, 0.0f32, 0.0f32),
            (_, true) => (31.0f32, 2.5f32, 30.0f32, 0.0f32, 0.0f32),
        };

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
        let lock_num = self.stats_lock_states.get("numLock").and_then(Value::as_bool).unwrap_or(false);
        let lock_caps = self.stats_lock_states.get("capsLock").and_then(Value::as_bool).unwrap_or(false);
        let lock_scr = self.stats_lock_states.get("scrollLock").and_then(Value::as_bool).unwrap_or(false);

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
                if is_peak { " · 最高频峰值" } else { "" },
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
                            .top(px(1.5))
                            .right(px(1.5))
                            .child(flame_vector_icon(9.0, Hsla::from(rgb(0xFEF08A)))),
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
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "config.set",
                                                json!({ "key": "/stats/keyboardLayout", "value": lid }),
                                            );
                                        }
                                        cx.notify();
                                    }))
                                }),
                        ),
                    ),
            )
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
                        .when(show_f_and_nav, |chassis| {
                            chassis.child(
                                v_flex()
                                    .gap(px(gap_px))
                                    .child(
                                        h_flex()
                                            .gap(px(gap_px))
                                            .children(KB_NAV_SYS_ROW.iter().map(|spec| render_cap(*spec, key_h))),
                                    )
                                    .child(div().h(px(section_gap)))
                                    .children(KB_NAV_EDIT_ROWS.iter().map(|row| {
                                        h_flex()
                                            .gap(px(gap_px))
                                            .children(row.iter().map(|spec| render_cap(*spec, key_h)))
                                    }))
                                    .child(div().h(px(key_h)))
                                    .child(
                                        h_flex()
                                            .gap(px(gap_px))
                                            .child(div().w(px(unit_px)).h(px(key_h)))
                                            .child(render_cap(KB_NAV_ARROW_UP, key_h))
                                            .child(div().w(px(unit_px)).h(px(key_h))),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(gap_px))
                                            .child(render_cap(KB_NAV_ARROW_LEFT, key_h))
                                            .child(render_cap(KB_NAV_ARROW_DOWN, key_h))
                                            .child(render_cap(KB_NAV_ARROW_RIGHT, key_h)),
                                    ),
                            )
                        })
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
                                    .child(
                                        h_flex()
                                            .gap(px(gap_px))
                                            .children(KB_NUMPAD_ROW1.iter().map(|spec| render_cap(*spec, key_h))),
                                    )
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
                            .child(div().text_size(px(11.8)).text_color(pal.text_muted).child("热力色阶：空闲"))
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
                            .child(div().text_size(px(11.8)).text_color(pal.text_muted).child("高频峰值")),
                    )
                    .child(if let Some((_, full_name, cnt)) = peak_key {
                        let pct = if total_vk_hits > 0 {
                            (cnt as f64 / total_vk_hits as f64) * 100.0
                        } else {
                            0.0
                        };
                        h_flex()
                            .px(px(9.0))
                            .py(px(3.5))
                            .rounded(px(R_CHIP))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(6.0))
                            .items_center()
                            .child(flame_vector_icon(12.5, Hsla::from(rgb(0xEA580C))))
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
    // 6. 性能与内存治理工作台 (performance) — 4 维全中文画像 + 3 支柱 + 6 态筛选 + 22 项 6 层策略矩阵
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
        let _set_idle_min = budgets.and_then(|b| b.get("settingsIdleDestroyMin")).and_then(Value::as_u64).unwrap_or(5);
        let _srch_idle_min = budgets.and_then(|b| b.get("searchIdleDestroyMin")).and_then(Value::as_u64).unwrap_or(10);
        let idle_ws_mb = budgets.and_then(|b| b.get("idlePrivateWsWatermarkMB")).and_then(Value::as_u64).unwrap_or(64);
        let hdd_guard = budgets.and_then(|b| b.get("hddPagefileGuardActive")).and_then(Value::as_bool).unwrap_or(false);
        let inpaint_dml = budgets.and_then(|b| b.get("inpaintUseDirectMlGpu")).and_then(Value::as_bool).unwrap_or(true);
        let inpaint_side = budgets.and_then(|b| b.get("inpaintMaxInferSide")).and_then(Value::as_u64).unwrap_or(1024);
        let reduced_gpu = budgets
            .and_then(|b| b.get("reducedWebViewGpuEffects"))
            .and_then(Value::as_bool)
            .unwrap_or(is_remote);

        // 实时联动用户设置域
        let search_dom = self.domains.get("search");
        let search_mem_mode = search_dom
            .and_then(|s| s.get("memoryMode"))
            .and_then(Value::as_str)
            .unwrap_or("balanced");
        let search_mem_zh = match search_mem_mode {
            "low" | "eco" | "minimal" => "极简省内存",
            "high" | "fast" => "极速优先",
            _ => "均衡自适应",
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
        let _auto_release_settings = self
            .domains
            .get("general")
            .and_then(|g| g.get("autoReleaseSettingsMemory"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        // 4 维全中文硬件画像翻译（0 裸英文枚举！）
        let mem_tier_zh = match mem_tier_raw.to_ascii_lowercase().as_str() {
            "low" | "constrained" | "compact" => "低内存保守档",
            "high" | "high_capacity" | "highcapacity" | "abundant" => "高容量充裕档",
            _ => "均衡自适应档",
        };
        let storage_zh = match storage_raw.to_ascii_lowercase().as_str() {
            "hdd" | "mechanical" => "机械硬盘 (HDD)",
            "nvme" => "高速固态盘 (NVMe)",
            _ => "高速固态盘 (SSD)",
        };
        let os_zh = match os_raw.to_ascii_lowercase().as_str() {
            "win10" => "Windows 10",
            "win11" => "Windows 11",
            "server" => "Windows Server",
            _ => "Windows 桌面环境",
        };
        let gpu_cls_zh = match gpu_cls_raw.to_ascii_lowercase().as_str() {
            "discrete" | "dedicated" => "独立显卡加速",
            "software" | "warp" | "cpu" => "软件兼容渲染",
            _ => "集成核显加速",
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
        let gpui_mem_policy = self
            .domains
            .get("general")
            .and_then(|v| v.get("gpuiMemoryPolicy"))
            .and_then(Value::as_str)
            .or_else(|| {
                self.perf_profile
                    .get("budgets")
                    .and_then(|b| b.get("gpuiMemoryPolicy"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("warm_standby")
            .to_string();
        let is_warm_standby = gpui_mem_policy != "auto_exit";
        let gpui_exit_hint = if hdd_guard || app_data_hdd {
            "10 分钟自动归零"
        } else {
            "45 秒自动归零"
        };
        let popup_destroy_hint = if hdd_guard || app_data_hdd {
            "120 秒"
        } else {
            "45 秒"
        };
        let search_gpui_destroy_hint = if hdd_guard || app_data_hdd {
            "10 分钟"
        } else {
            "3 分钟"
        };

        // 22 项 6 大架构层级透明治理策略模型
        struct PerfPolicyItem {
            layer: &'static str,
            mech: &'static str, // "on_demand" | "budget_cap" | "release_on_close" | "idle_reclaim" | "kernel_guard"
            title: &'static str,
            desc: String,
            param_badge: String,
            nav_target: Option<(&'static str, &'static str, &'static str)>, // (page_id, sub_tab, btn_label)
        }

        let policies: Vec<PerfPolicyItem> = vec![
            // 层级 1 · 核心引擎与窗口壳层 (4)
            PerfPolicyItem {
                layer: "core",
                mech: "idle_reclaim",
                title: "GPUI 0.3 全窗归零自动退场 / 极速热待命",
                desc: if is_warm_standby {
                    "当前为「极速热待命」模式：所有窗口关闭后销毁显存帧缓冲并修剪工作集，仅留空壳宿主换取 <35ms 瞬开".into()
                } else {
                    format!(
                        "当前为「智能退场归零」模式：全部窗口关闭并静置后自动优雅退场（{gpui_exit_hint}），后台界面内存归 0.0 MB"
                    )
                },
                param_badge: if is_warm_standby {
                    "热待命 · <35ms".into()
                } else {
                    format!("{gpui_exit_hint} · 0 MB")
                },
                nav_target: None,
            },
            PerfPolicyItem {
                layer: "core",
                mech: "release_on_close",
                title: "浮窗 SwapChain 精准销毁与重图瞬释",
                desc: format!(
                    "托盘与超级面板隐藏 {popup_destroy_hint} 后自动销毁 D3D11 SwapChain；离开截图历史或隐藏秒搜立即释放图标与缩略图纹理（当前宿主：{gpui_ws:.1} MB）"
                ),
                param_badge: format!("浮窗 {popup_destroy_hint} 销毁"),
                nav_target: Some(("general", "", "渲染引擎")),
            },
            PerfPolicyItem {
                layer: "core",
                mech: "idle_reclaim",
                title: "主引擎空闲物理工作集冷路径修剪",
                desc: format!(
                    "当核心后台私有工作集高于 {idle_ws_mb} MB 且处于完全闲置窗口期时，柔和归还冗余页帧给操作系统"
                ),
                param_badge: format!("水位 {idle_ws_mb} MB"),
                nav_target: None,
            },
            PerfPolicyItem {
                layer: "core",
                mech: "kernel_guard",
                title: "机械硬盘与远程桌面防抖护栏",
                desc: if hdd_guard || app_data_hdd {
                    "检测到机械硬盘介质：自动抑制高频页面文件换入换出与非必要特效，防止磁盘 I/O 卡顿".into()
                } else if is_remote || reduced_gpu {
                    "检测到远程桌面会话：自动降效动画与透明合成，优先保障远程帧率与带宽".into()
                } else {
                    "当前为本地高速固态盘环境：自动启用全速直通管线，仍保留异常水位保护".into()
                },
                param_badge: if hdd_guard { "HDD 护栏激活".into() } else if is_remote { "RDP 降效".into() } else { "SSD 全速直通".into() },
                nav_target: None,
            },
            // 层级 2 · 全局搜索与文件增强 (4)
            PerfPolicyItem {
                layer: "search_files",
                mech: "on_demand",
                title: "搜索服务 DEMAND_START 按需冷启",
                desc: format!(
                    "开机与常规驻留绝不自启搜索服务，仅在显式呼出秒搜时按需启动；当前索引内存档位：{search_mem_zh}"
                ),
                param_badge: format!("按需启动 · {search_mem_zh}"),
                nav_target: Some(("search", "", "搜索设置")),
            },
            PerfPolicyItem {
                layer: "search_files",
                mech: "idle_reclaim",
                title: "搜索窗口驻留与闲置释放策略",
                desc: if search_resident {
                    "已开启窗口热驻留：毫秒级瞬时弹出，隐藏时仅释放图标与结果缓存，保留窗口壳体".into()
                } else {
                    format!("搜索窗口隐藏时立即卸下图标纹理，静置 {search_gpui_destroy_hint} 后销毁 GPU 帧缓冲（GPUI 重建仅 ~30ms）")
                },
                param_badge: if search_resident { "热驻留开启".into() } else { format!("{search_gpui_destroy_hint} 销毁") },
                nav_target: Some(("search", "", "窗口策略")),
            },
            PerfPolicyItem {
                layer: "search_files",
                mech: "release_on_close",
                title: "QuickLook 空格快速预览即用即释",
                desc: "按空格瞬间按需解码预览目标，关闭悬浮预览窗时立刻销毁解码缓冲区与文件句柄".into(),
                param_badge: "关窗零残留".into(),
                nav_target: Some(("plugins", "", "模块管理")),
            },
            PerfPolicyItem {
                layer: "search_files",
                mech: "on_demand",
                title: "文件对话框助手惰性挂载",
                desc: "仅在检测到标准 Windows 打开/保存文件对话框时按需挂载收藏导航栏，平时零 UI 负载".into(),
                param_badge: "事件按需触发".into(),
                nav_target: Some(("dialog_enhancer", "", "对话框助手")),
            },
            // 层级 3 · 截图、贴图、历史与录屏 (5)
            PerfPolicyItem {
                layer: "capture_media",
                mech: "budget_cap",
                title: "桌面贴图热像素内存硬上限",
                desc: format!(
                    "超过 {pin_budget_mb} MB 像素预算的冷贴图自动分级降载压缩，避免多张 4K 贴图撑爆内存"
                ),
                param_badge: format!("上限 {pin_budget_mb} MB"),
                nav_target: Some(("capture", "pin", "贴图设置")),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "budget_cap",
                title: "截图历史缓存与缩略图封顶",
                desc: format!(
                    "内存热缓存严格限制在 {hist_budget_mb} MB 以内，历史大图按需从本地磁盘流式读取"
                ),
                param_badge: format!("上限 {hist_budget_mb} MB"),
                nav_target: Some(("history", "", "截图历史")),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "release_on_close",
                title: "截图标注画布与 DIB 退场即释",
                desc: "每次截图完成或取消后立即销毁 Direct2D 渲染目标、屏幕快照位图与标注撤销栈".into(),
                param_badge: "退场冷修剪".into(),
                nav_target: Some(("capture", "capture", "截图设置")),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "release_on_close",
                title: "演播室录屏编码缓冲区回收",
                desc: "仅在录屏期间分配 WGC 帧队列与硬件编码缓冲，停止录制写盘完成后全额回收显存与内存".into(),
                param_badge: "停录全量回收".into(),
                nav_target: Some(("capture", "recording", "录屏设置")),
            },
            PerfPolicyItem {
                layer: "capture_media",
                mech: "budget_cap",
                title: "Picasa 看图器按需解码与预取限额",
                desc: "独立轻量进程运行，仅缓存当前及邻近少量图片帧，退出看图器瞬间归还全部内存".into(),
                param_badge: "独立即退进程".into(),
                nav_target: Some(("picasa_viewer", "", "看图器设置")),
            },
            // 层级 4 · 离线 AI、OCR 与图像修复 (3)
            PerfPolicyItem {
                layer: "ai_ocr",
                mech: "on_demand",
                title: "离线 PP-OCR 独立推理进程按需启停",
                desc: format!(
                    "首次识字时才加载 ONNX 推理子进程；连续 {ocr_idle_sec} 秒无识字请求自动优雅退出，释放数百 MB 模型内存"
                ),
                param_badge: format!("{ocr_idle_sec} 秒自动退出"),
                nav_target: Some(("ocr", "", "OCR 设置")),
            },
            PerfPolicyItem {
                layer: "ai_ocr",
                mech: "budget_cap",
                title: "MI-GAN 智能消除推理分辨率与 DirectML 预算",
                desc: format!(
                    "根据本机显卡显存自动决策推理通道：{}，最大推理边长封顶 {inpaint_side} px 防显存溢出",
                    if inpaint_dml { "DirectML GPU 硬件加速" } else { "CPU 稳态回退模式" }
                ),
                param_badge: format!("{} · ≤{inpaint_side}px", if inpaint_dml { "DirectML" } else { "CPU" }),
                nav_target: Some(("ocr", "inpaint", "智能消除")),
            },
            PerfPolicyItem {
                layer: "ai_ocr",
                mech: "idle_reclaim",
                title: "划词翻译与语言会话冷释放",
                desc: "仅在翻译动作触发时建立上下文连接与悬浮窗，无交互一段时间后自动释放会话资源".into(),
                param_badge: "按需冷释放".into(),
                nav_target: Some(("ocr", "translate", "翻译设置")),
            },
            // 层级 5 · 剪贴板、待办与动作流 (3)
            PerfPolicyItem {
                layer: "productivity",
                mech: "idle_reclaim",
                title: "历史剪贴板浮窗闲置销毁",
                desc: format!(
                    "主列表按需分页读取 SQLite；弹窗关闭并静置 {clip_idle_min} 分钟后自动销毁视图渲染实例"
                ),
                param_badge: format!("{clip_idle_min} 分钟销毁"),
                nav_target: Some(("clipboard", "", "剪贴板设置")),
            },
            PerfPolicyItem {
                layer: "productivity",
                mech: "budget_cap",
                title: "待办清单 WAL 引擎与已完成虚拟折叠",
                desc: "GPUI 0.3 原生窗口直连零依赖 WAL 存储，千条已完成任务默认折叠并按需分段渲染，关窗即释显存".into(),
                param_badge: "WAL + 折叠渲染".into(),
                nav_target: Some(("todo", "", "待办设置")),
            },
            PerfPolicyItem {
                layer: "productivity",
                mech: "release_on_close",
                title: "动作流与超级面板瞬时唤醒即释",
                desc: "动作流管道与上下文超级面板执行完成后立即回收临时文本与图像上下文缓冲区".into(),
                param_badge: "执行完即释".into(),
                nav_target: Some(("workflows", "", "动作流")),
            },
            // 层级 6 · 输入钩子、窗口管理与演示浮层 (3)
            PerfPolicyItem {
                layer: "input_overlay",
                mech: "on_demand",
                title: "窗口管理 WindowKit 子进程按需托管",
                desc: if wm_enabled {
                    "已启用 WindowKit 独立轻量代理，仅在拖拽吸附与工作区切换时响应".into()
                } else {
                    "当前已停用 WindowKit，后台零子进程、零内存与零钩子开销".into()
                },
                param_badge: if wm_enabled { "独立轻代理运行".into() } else { "已停用 · 0 MB".into() },
                nav_target: Some(("window_manager", "", "窗口管理")),
            },
            PerfPolicyItem {
                layer: "input_overlay",
                mech: "kernel_guard",
                title: "热路径零修剪防微卡顿铁律",
                desc: "1000Hz 鼠标钩子、手势追踪、打字连击与 60FPS 动画期间严禁调用工作集修剪，彻底杜绝软缺页掉帧".into(),
                param_badge: "热路径零中断".into(),
                nav_target: Some(("gesture", "", "手势设置")),
            },
            PerfPolicyItem {
                layer: "input_overlay",
                mech: "kernel_guard",
                title: "演示特效局部最小包围盒渲染",
                desc: "水波纹、流光轨迹与划线仅按活跃元素动态分配 100–300px 微型浮层，减少 99% GPU 合成并避让专注助手".into(),
                param_badge: "微视口合成".into(),
                nav_target: Some(("spotlight", "", "特效设置")),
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

        let mech_pills: &[(&str, &str)] = &[
            ("all", "全部策略"),
            ("on_demand", "按需启动"),
            ("budget_cap", "预算封顶"),
            ("release_on_close", "即用即释"),
            ("idle_reclaim", "定时回收"),
            ("kernel_guard", "内核护栏"),
        ];

        let mech_meta = |m: &str| -> (&'static str, Hsla) {
            match m {
                "on_demand" => ("按需启动", pal.accent),
                "budget_cap" => ("预算封顶", pal.warning),
                "release_on_close" => ("即用即释", pal.success),
                "idle_reclaim" => ("定时回收", pal.accent),
                _ => ("内核护栏", pal.text_muted),
            }
        };

        let layers: &[(&str, &str, &str)] = &[
            ("core", "层级 1 · 核心引擎与窗口壳层", "cpu"),
            ("search_files", "层级 2 · 全局搜索与文件增强", "search"),
            ("capture_media", "层级 3 · 截图、贴图、历史与录屏", "camera"),
            ("ai_ocr", "层级 4 · 离线 AI、OCR 与图像修复", "scan-text"),
            ("productivity", "层级 5 · 剪贴板、待办与动作流", "layers"),
            ("input_overlay", "层级 6 · 输入钩子、窗口管理与演示浮层", "shield"),
        ];

        let mut root = v_flex()
            .gap(px(14.0))
            // 1. 实时双进程遥测 + 一键释放闲置内存控制条
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                v_flex()
                                    .gap(px(2.5))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(lucide_svg("memory-stick", 15.0).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(px(14.2))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("实时双进程遥测 & 冷路径物理内存修剪"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child("遵循「冷路径退场修剪、热操作期间绝不修剪」铁律，支持一键主动归还冗余物理工作集"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        std_button("perf-refresh", "重新采样", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("refresh-cw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fetch_domain_for_page("performance", cx);
                                                this.toast_text = Some(("已刷新硬件画像与实时双进程内存遥测".into(), false));
                                                cx.notify();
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
                                                    "已完成主引擎与闲置组件物理内存工作集修剪",
                                                    "performance",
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
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .child(metric_tile(
                                "主引擎物理工作集",
                                if host_ws > 0.0 {
                                    format!("{host_ws:.1} MB")
                                } else {
                                    "待联机采样".into()
                                },
                                Some(format!("主进程 CPU 瞬时占用 {:.1}%", cpu_pct)),
                                true,
                                pal,
                            ))
                            .child(metric_tile(
                                "GPUI 原生界面宿主",
                                format!("{gpui_ws:.1} MB"),
                                Some(if is_warm_standby {
                                    "极速热待命（关窗销毁帧缓冲，保留空壳 <35ms 瞬开）".into()
                                } else {
                                    format!("智能退场归零（全窗关闭后 {gpui_exit_hint} 至 0 MB）")
                                }),
                                false,
                                pal,
                            )),
                    )
                    .child(flat_divider(pal))
                    // GPUI 0.3 双模内存策略切换器（策略 1 与策略 2 共存，由用户自由选择）
                    .child(
                        v_flex()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        v_flex()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child("GPUI 界面空闲回收策略（双模自由切换）"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.8))
                                                    .text_color(pal.text_muted)
                                                    .child("关闭全部界面窗口后，按需在「后台 0 MB 彻底退场」与「<35ms 极速热待命」间随时切换"),
                                            ),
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
                                            .id("perf-gpui-policy-standby")
                                            .flex_1()
                                            .min_w_0()
                                            .p(px(11.0))
                                            .rounded(px(R_CONTROL))
                                            .gap(px(4.0))
                                            .cursor_pointer()
                                            .bg(if is_warm_standby {
                                                hex_alpha(0x2563EB, if pal.dark { 0x22 } else { 0x0E })
                                            } else {
                                                pal.surface_elevated
                                            })
                                            .border_1()
                                            .border_color(if is_warm_standby {
                                                pal.accent
                                            } else {
                                                pal.border_hairline
                                            })
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(obj) = this.domains.entry("general".into()).or_insert_with(|| json!({})).as_object_mut() {
                                                    obj.insert("gpuiMemoryPolicy".into(), json!("warm_standby"));
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "general.updateSettings",
                                                    json!({ "gpuiMemoryPolicy": "warm_standby" }),
                                                    "已切换为「极速热待命」：关窗释放显存并保留空壳 15ms 级瞬弹",
                                                    "performance",
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.8))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if is_warm_standby {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_primary
                                                            })
                                                            .child("极速热待命（推荐）"),
                                                    )
                                                    .child(status_pill(
                                                        if is_warm_standby { pal.success } else { pal.text_muted },
                                                        "15ms 瞬弹",
                                                        pal,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(pal.text_secondary)
                                                    .child("关闭窗口后自动销毁空闲 SwapChain 帧缓冲并执行工作集软修剪，仅保留轻量化空壳（约 12~18 MB），换取右键托盘与 Alt+Space 永久毫秒级瞬弹"),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .id("perf-gpui-policy-auto")
                                            .flex_1()
                                            .min_w_0()
                                            .p(px(11.0))
                                            .rounded(px(R_CONTROL))
                                            .gap(px(4.0))
                                            .cursor_pointer()
                                            .bg(if !is_warm_standby {
                                                hex_alpha(0x2563EB, if pal.dark { 0x22 } else { 0x0E })
                                            } else {
                                                pal.surface_elevated
                                            })
                                            .border_1()
                                            .border_color(if !is_warm_standby {
                                                pal.accent
                                            } else {
                                                pal.border_hairline
                                            })
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(obj) = this.domains.entry("general".into()).or_insert_with(|| json!({})).as_object_mut() {
                                                    obj.insert("gpuiMemoryPolicy".into(), json!("auto_exit"));
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "general.updateSettings",
                                                    json!({ "gpuiMemoryPolicy": "auto_exit" }),
                                                    "已切换为「智能退场归零」：全部界面关闭后自动退场归 0 MB",
                                                    "performance",
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.8))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if !is_warm_standby {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_primary
                                                            })
                                                            .child("智能退场归零（极客省内存）"),
                                                    )
                                                    .child(status_pill(
                                                        if !is_warm_standby { pal.accent } else { pal.text_muted },
                                                        "闲置 0 MB",
                                                        pal,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(pal.text_secondary)
                                                    .child("自动适配硬件画像（SSD 45 秒 / HDD 10 分钟），全窗关闭后优雅退出至 0 MB；下次呼出需冷启约 0.4 秒，适合 4GB 极低内存设备"),
                                            ),
                                    ),
                            ),
                    ),
            )
            // 2. 4 维全中文跨硬件自适应画像卡（彻底消灭裸英文枚举）
            .child(section_heading("本机 4 维跨硬件自适应画像", pal))
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(metric_tile(
                        "内存档位",
                        mem_tier_zh,
                        Some(if total_gb > 0.0 {
                            format!("系统物理内存 {:.0} GB", total_gb)
                        } else {
                            "自动按本机内存缩放预算".into()
                        }),
                        false,
                        pal,
                    ))
                    .child(metric_tile(
                        "存储介质",
                        storage_zh,
                        Some(if app_data_hdd {
                            "数据目录位于机械盘 · 防抖护栏已就绪".into()
                        } else if hdd_guard {
                            "页面文件防抖护栏已激活".into()
                        } else {
                            "固态盘高速直通模式".into()
                        }),
                        false,
                        pal,
                    ))
                    .child(metric_tile(
                        "系统环境",
                        os_zh,
                        Some(if is_remote {
                            "远程桌面会话 · 已启用轻量降效".into()
                        } else {
                            "本地桌面会话 · 原生硬件圆角".into()
                        }),
                        false,
                        pal,
                    ))
                    .child(metric_tile(
                        "图形与 AI 加速",
                        gpu_cls_zh,
                        Some(format!(
                            "{} · {}",
                            if vram_mb > 0 {
                                format!("显存 {:.1} GB", vram_mb as f64 / 1024.0)
                            } else {
                                self.diag.gpu.primary_adapter_name.clone()
                            },
                            if inpaint_dml {
                                format!("DirectML ≤{inpaint_side}px")
                            } else {
                                format!("CPU 推理 ≤{inpaint_side}px")
                            }
                        )),
                        false,
                        pal,
                    )),
            )
            // 3. 3 大核心内存预期支柱卡（动态绑定真实参数）
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .children(
                        [
                            (
                                "zap",
                                "按需冷启 · 零闲置驻留",
                                format!("搜索按需冷启、OCR 闲置 {ocr_idle_sec} 秒自动退场，未开启模块 0 MB 占用"),
                            ),
                            (
                                "gauge",
                                "动态预算 · 峰值硬上限",
                                format!("贴图热像素封顶 {pin_budget_mb} MB、历史缓存封顶 {hist_budget_mb} MB，拒绝内存泄漏"),
                            ),
                            (
                                "shield",
                                "冷路径修剪 · 热操作零卡顿",
                                format!("空闲水位 {idle_ws_mb} MB 静默归还页帧，键鼠/手势热路径绝不触发修剪"),
                            ),
                        ]
                        .into_iter()
                        .map(|(ic, title, desc)| {
                            v_flex()
                                .flex_1()
                                .min_w(px(190.0))
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .gap(px(5.0))
                                .child(
                                    h_flex()
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(lucide_svg(ic, 14.5).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(px(12.8))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(title),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(pal.text_muted)
                                        .child(desc),
                                )
                        }),
                    ),
            )
            // 4. 6 态治理机制筛选药丸条
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(section_heading(
                        format!("6 大架构层级 · 22 项透明治理矩阵 ({} 项)", policies.len()),
                        pal,
                    ))
                    .child(
                        h_flex()
                            .gap(px(5.0))
                            .flex_wrap()
                            .children(mech_pills.iter().map(|(mid, lbl)| {
                                let cnt = count_mech(mid);
                                let active = mech_filter == *mid;
                                let next_m = (*mid).to_string();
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
                    ),
            );

        // 5. 6 大架构层级完整 22 项策略清单（带设置直达按钮）
        for (layer_id, layer_title, layer_icon) in layers {
            let matched: Vec<&PerfPolicyItem> = policies
                .iter()
                .filter(|p| p.layer == *layer_id)
                .filter(|p| mech_filter == "all" || p.mech == mech_filter)
                .collect();
            if matched.is_empty() {
                continue;
            }
            root = root.child(
                elevated_card(pal)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .px(px(16.0))
                            .py(px(10.0))
                            .bg(pal.surface_elevated)
                            .border_b_1()
                            .border_color(pal.divider)
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg(layer_icon, 14.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(px(12.8))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(*layer_title),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.8))
                                    .text_color(pal.text_muted)
                                    .child(format!("{} 项策略", matched.len())),
                            ),
                    )
                    .children(matched.into_iter().enumerate().map(|(idx, item)| {
                        let (m_lbl, m_col) = mech_meta(item.mech);
                        h_flex()
                            .w_full()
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
                                    .gap(px(3.0))
                                    .child(
                                        h_flex()
                                            .gap(px(7.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(item.title),
                                            )
                                            .child(status_pill(m_col, m_lbl, pal)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child(item.desc.clone()),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(R_CHIP))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .text_size(px(11.8))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(item.param_badge.clone()),
                                    )
                                    .when_some(item.nav_target, |r, (target_page, sub_tab, btn_lbl)| {
                                        r.child(
                                            std_button(
                                                SharedString::from(format!("perf-nav-{layer_id}-{idx}")),
                                                btn_lbl,
                                                BTN_H_COMPACT,
                                            )
                                            .ghost()
                                            .icon(t3k_btn_icon("chevron-right"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let tab_opt = (!sub_tab.is_empty()).then(|| sub_tab.to_string());
                                                this.navigate(target_page, tab_opt, cx);
                                            })),
                                        )
                                    }),
                            )
                    })),
            );
        }

        root
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 7. 关于与开源信息工作台 (about) — 彻底重铸（0 原始 JSON！完整中文更新状态机 + SignPath 致谢）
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
            .unwrap_or("2.3.x")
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

        let is_ready = upd_status_raw.eq_ignore_ascii_case("readyToInstall") || ready_flag;
        let is_downloading = upd_status_raw.eq_ignore_ascii_case("downloading");
        let is_checking = upd_status_raw.eq_ignore_ascii_case("checking");
        let is_error = upd_status_raw.eq_ignore_ascii_case("error") || !upd_error_raw.is_empty();
        let is_available =
            (upd_status_raw.eq_ignore_ascii_case("available") || has_update) && !is_ready && !is_downloading;
        let is_up_to_date = upd_status_raw.eq_ignore_ascii_case("upToDate");
        let is_unavailable = upd_status_raw.eq_ignore_ascii_case("unavailable");

        let (upd_badge_zh, upd_badge_col) = if is_ready {
            ("安装包已校验就绪", pal.success)
        } else if is_downloading {
            ("正在下载新版本", pal.accent)
        } else if is_checking {
            ("正在检查更新", pal.accent)
        } else if is_error {
            ("更新遇到异常", pal.danger)
        } else if is_available {
            ("发现新版本", pal.accent)
        } else if is_up_to_date {
            ("已是最新版本", pal.success)
        } else if is_unavailable {
            ("当前环境不可自动更新", pal.text_muted)
        } else {
            ("更新通道就绪", pal.text_muted)
        };

        let upd_error_zh = match upd_error_raw {
            "checksumMismatch" => "安装包 SHA-256 完整性校验未通过，出于安全已自动丢弃临时文件，请点击重试下载或前往 GitHub 手动获取。".to_string(),
            "downloadFailed" => "安装包下载中断或网络超时，请检查网络连接后点击「重试下载」。".to_string(),
            "rateLimited" => "GitHub 发布接口短时间请求频率受限，请稍候片刻再检查更新。".to_string(),
            other if !other.is_empty() => format!("更新过程发生异常：{other}"),
            _ => String::new(),
        };

        let story_open = self.ui_flags.get("about_story_open").copied().unwrap_or(false);
        let stack_open = self.ui_flags.get("about_stack_open").copied().unwrap_or(false);
        let rel_url_open = release_url.clone();
        let rel_url_ready = release_url.clone();

        v_flex()
            .gap(px(14.0))
            // 1. 旗舰品牌名片卡 + 作者/仓库/协议三元外链
            .child(
                elevated_card(pal)
                    .p(px(18.0))
                    .gap(px(14.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(14.0))
                            .child(
                                h_flex()
                                    .gap(px(14.0))
                                    .items_center()
                                    .child(tools3000_brand_logo_framed(pal, 54.0, 36.0))
                                    .child(
                                        v_flex()
                                            .gap(px(3.0))
                                            .child(
                                                h_flex()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(px(17.5))
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(pal.text_primary)
                                                            .child("Tools3000"),
                                                    )
                                                    .child(status_pill(pal.accent, format!("v{app_ver}"), pal))
                                                    .child(status_pill(
                                                        if is_portable { pal.accent } else { pal.success },
                                                        if is_portable { "便携版" } else { "标准安装版" },
                                                        pal,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.2))
                                                    .text_color(pal.text_muted)
                                                    .child(format!(
                                                        "构建日期 {build_date} · 面向 Windows 效率用户的零侵入原生桌面效率套件"
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "about-check-upd",
                                            if is_checking { "正在检查..." } else { "检查更新" },
                                            BTN_H_STANDARD,
                                        )
                                        .primary()
                                        .disabled(is_checking || is_downloading)
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(obj) = this.update_state.as_object_mut() {
                                                obj.insert("status".into(), json!("checking"));
                                                obj.remove("error");
                                            } else {
                                                this.update_state = json!({ "status": "checking" });
                                            }
                                            this.invoke_host_action_and_refresh(
                                                "app.checkForUpdate",
                                                json!({}),
                                                "已向发布通道发起最新版本检查",
                                                "about",
                                                cx,
                                            );
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        std_button("about-whats-new", "查看更新日志", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("sparkles"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.active_modal = Some(ActiveModal::WhatsNew);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        std_button("about-goto-perf", "性能与内存治理", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("memory-stick"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.navigate("performance", None, cx);
                                            })),
                                    )
                                    .child(
                                        std_button("about-feedback", "提交问题反馈", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("message-square-plus"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.active_modal = Some(ActiveModal::Feedback);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 作者与开源三元外链栏
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(
                                        [
                                            (
                                                "about-lnk-author",
                                                "code",
                                                "作者：Yy1 (@yuan278501381)",
                                                "https://github.com/yuan278501381",
                                            ),
                                            (
                                                "about-lnk-repo",
                                                "globe",
                                                "GitHub 开源仓库",
                                                "https://github.com/yuan278501381/tools3000",
                                            ),
                                            (
                                                "about-lnk-license",
                                                "shield",
                                                "GPL-3.0 开源协议 (LICENSE)",
                                                "https://github.com/yuan278501381/tools3000/blob/main/LICENSE",
                                            ),
                                        ]
                                        .into_iter()
                                        .map(|(bid, ic, lbl, url)| {
                                            let u = url.to_string();
                                            std_button(bid, lbl, BTN_H_COMPACT)
                                                .ghost()
                                                .icon(t3k_btn_icon(ic))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "system.openUrl",
                                                        json!({ "url": u }),
                                                        format!("已在浏览器打开：{lbl}"),
                                                        cx,
                                                    );
                                                }))
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("原生支持 Windows x64 / ARM64 双架构"),
                            ),
                    ),
            )
            // 2. 完整中文化更新通道状态机卡
            .child(
                elevated_card(pal)
                    .p(px(16.0))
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
                                    .flex_wrap()
                                    .child(lucide_svg("download", 15.0).text_color(upd_badge_col))
                                    .child(
                                        div()
                                            .text_size(px(13.8))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("版本更新通道"),
                                    )
                                    .child(status_pill(upd_badge_col, upd_badge_zh, pal))
                                    .when(!latest_ver.is_empty() && (is_available || is_ready || is_downloading), |r| {
                                        r.child(
                                            div()
                                                .text_size(px(12.2))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.accent_text)
                                                .child(format!("目标版本 v{latest_ver}")),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .when(is_ready, |row| {
                                        let u = rel_url_ready.clone();
                                        row.child(
                                            std_button("about-install-upd", "立即安装并重启", BTN_H_STANDARD)
                                                .primary()
                                                .icon(t3k_btn_icon("power"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "app.installUpdate",
                                                        json!({}),
                                                        "正在启动已校验的安装包并重启 Tools3000...".into(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            std_button("about-open-rel-rdy", "打开发布页", BTN_H_STANDARD)
                                                .outline()
                                                .icon(t3k_btn_icon("external-link"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "system.openUrl",
                                                        json!({ "url": u }),
                                                        "已在浏览器打开 GitHub Release 发布页".into(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                    })
                                    .when(is_available || is_error, |row| {
                                        let u = rel_url_open.clone();
                                        let dl_label = if is_error {
                                            "重试下载"
                                        } else if is_portable {
                                            "下载便携包"
                                        } else {
                                            "立即下载"
                                        };
                                        row.child(
                                            std_button("about-dl-upd", dl_label, BTN_H_STANDARD)
                                                .primary()
                                                .icon(t3k_btn_icon("download"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "app.downloadUpdate",
                                                        json!({}),
                                                        "已开始后台下载并校验新版本安装包",
                                                        "about",
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            std_button("about-open-rel", "打开发布页", BTN_H_STANDARD)
                                                .outline()
                                                .icon(t3k_btn_icon("external-link"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "system.openUrl",
                                                        json!({ "url": u }),
                                                        "已在浏览器打开 GitHub Release 发布页".into(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .when(is_available, |r2| {
                                            r2.child(
                                                std_button("about-dismiss-upd", "忽略此版本", BTN_H_STANDARD)
                                                    .ghost()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "app.dismissUpdate",
                                                            json!({}),
                                                            "已暂时忽略此版本更新提醒",
                                                            "about",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                        })
                                    }),
                            ),
                    )
                    // 实时下载进度条
                    .when(is_downloading, |col| {
                        let dl_mb = downloaded_bytes as f64 / (1024.0 * 1024.0);
                        let tot_mb = asset_size as f64 / (1024.0 * 1024.0);
                        let ratio = (progress_pct / 100.0).clamp(0.02, 1.0) as f32;
                        col.child(
                            v_flex()
                                .gap(px(6.0))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(12.2))
                                                .text_color(pal.text_secondary)
                                                .child(if asset_size > 0 {
                                                    format!("正在后台下载并校验 SHA-256：{dl_mb:.1} MB / {tot_mb:.1} MB")
                                                } else {
                                                    "正在从发布节点拉取新版本安装包...".to_string()
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.2))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(format!("{progress_pct:.0}%")),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(7.0))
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
                                ),
                        )
                    })
                    // 语义红错误告警条
                    .when(!upd_error_zh.is_empty(), |col| {
                        col.child(
                            h_flex()
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(hex_alpha(0xEF4444, if pal.dark { 0x22 } else { 0x12 }))
                                .border_1()
                                .border_color(hex_alpha(0xEF4444, 0x70))
                                .gap(px(8.0))
                                .items_center()
                                .child(lucide_svg("circle-alert", 14.5).text_color(pal.danger))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(12.2))
                                        .text_color(pal.danger)
                                        .child(upd_error_zh.clone()),
                                ),
                        )
                    })
                    // 平稳态中文说明
                    .when(!is_downloading && upd_error_zh.is_empty(), |col| {
                        let note = if is_ready {
                            format!("新版本 v{latest_ver} 已下载并通过 SHA-256 哈希验真，点击「立即安装并重启」无缝就地升级。")
                        } else if is_available {
                            format!("检测到官方新版本 v{latest_ver}，安装包支持自动校验与零数据丢失就地升级。")
                        } else if is_up_to_date {
                            format!("当前运行的 v{app_ver} 已是最新正式版本。")
                        } else if is_checking {
                            "正在连接 GitHub Releases 核对最新发行版本...".to_string()
                        } else if is_unavailable {
                            "当前构建或离线环境未启用自动更新，可随时前往 GitHub Releases 获取最新版。".to_string()
                        } else {
                            "所有官方发行包均经 SHA-256 校验与代码签名保护；点击上方「检查更新」即可获取最新版本。".to_string()
                        };
                        col.child(div().text_size(px(12.2)).text_color(pal.text_muted).child(note))
                    }),
            )
            // 3. 产品缘起与社区共创卡（3 横向理念支柱 + 可折叠作者自述）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("产品缘起与工程理念"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child("把十余款零散的桌面小工具收敛为统一、克制、极速的原生效率底座"),
                                    ),
                            )
                            .child(
                                std_button(
                                    "about-toggle-story",
                                    if story_open { "收起作者自述" } else { "展开作者自述" },
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon(if story_open {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let cur = this.ui_flags.get("about_story_open").copied().unwrap_or(false);
                                    this.ui_flags.insert("about_story_open".into(), !cur);
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .children(
                                [
                                    (
                                        "shield",
                                        "零侵入架构",
                                        "不写入系统字体库、不劫持浏览器主页、所有模块均支持独立停用与一键彻底卸载。",
                                    ),
                                    (
                                        "sparkles",
                                        "开源共创演进",
                                        "全部源码与发版流水线在 GitHub 公开透明，每一个高频痛点都来自社区真实反馈打磨。",
                                    ),
                                    (
                                        "zap",
                                        "静谧效率哲学",
                                        "平时藏身托盘近乎零感知，抬手之间毫秒响应，把注意力 100% 归还给手头真正的工作。",
                                    ),
                                ]
                                .into_iter()
                                .map(|(ic, title, desc)| {
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(180.0))
                                        .p(px(12.0))
                                        .rounded(px(R_CARD))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(5.0))
                                        .child(
                                            h_flex()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(lucide_svg(ic, 14.0).text_color(pal.accent_text))
                                                .child(
                                                    div()
                                                        .text_size(px(12.8))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(title),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(pal.text_muted)
                                                .child(desc),
                                        )
                                }),
                            ),
                    )
                    .when(story_open, |card| {
                        card.child(flat_divider(pal)).child(
                            v_flex()
                                .p(px(12.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(12.4))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child("致每一位重视手感的 Windows 用户"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.2))
                                        .text_color(pal.text_secondary)
                                        .child("最初开发 Tools3000，是因为每换一台新电脑都要折腾截图、贴图、剪贴板、手势、搜索、分屏、对话框快跳、看图器等七八个彼此打架的工具，既占满托盘又互相抢占热键。于是决定用现代 C++20 与 Rust/GPUI 从零打磨一套统一、克制、可按需启停、绝不打扰人的开源桌面工具箱。感谢每一位提交 Issue、建议和 PR 的朋友，让 Tools3000 在真实桌面场景中不断进化。"),
                                ),
                        )
                    }),
            )
            // 4. 官网透明双卡 (compare.html & stats.html)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(12.0))
                    .child(
                        elevated_card(pal)
                            .id("about-card-compare")
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .p(px(15.0))
                            .gap(px(10.0))
                            .cursor_pointer()
                            .hover(move |s| s.border_color(pal.accent))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "system.openUrl",
                                    json!({ "url": "https://tools3000.org/compare.html" }),
                                    "已在浏览器打开功能边界与实机对比页".into(),
                                    cx,
                                );
                            }))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(lucide_svg("gauge", 15.0).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(px(13.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("功能边界与实机内存对比"),
                                            ),
                                    )
                                    .child(lucide_svg("external-link", 13.5).text_color(pal.text_muted)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("客观对比各单项经典工具的定位差异、冷启耗时与真实任务管理器内存占用 (tools3000.org/compare.html)"),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(status_pill(pal.success, "待机低至 ~20 MB", pal))
                                    .child(status_pill(pal.accent, "模块按需冷启", pal))
                                    .child(status_pill(pal.text_muted, "实机公开基准", pal)),
                            ),
                    )
                    .child(
                        elevated_card(pal)
                            .id("about-card-stats")
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .p(px(15.0))
                            .gap(px(10.0))
                            .cursor_pointer()
                            .hover(move |s| s.border_color(pal.accent))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "system.openUrl",
                                    json!({ "url": "https://tools3000.org/stats.html" }),
                                    "已在浏览器打开公开实时统计与零隐私声明页".into(),
                                    cx,
                                );
                            }))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(lucide_svg("chart-column", 15.0).text_color(pal.success))
                                            .child(
                                                div()
                                                    .text_size(px(13.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("公开实时统计与零隐私声明"),
                                            ),
                                    )
                                    .child(lucide_svg("external-link", 13.5).text_color(pal.text_muted)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("所有匿名聚合分布完全对外公开，可在常规设置中随时查看 3 槽脱钩心跳载荷 (tools3000.org/stats.html)"),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(status_pill(pal.success, "零设备 ID", pal))
                                    .child(status_pill(pal.accent, "3 槽物理脱钩", pal))
                                    .child(status_pill(pal.text_muted, "全开源可审计", pal)),
                            ),
                    ),
            )
            // 5. 可折叠「技术栈与开源组件矩阵」（默认折叠，4 梯队）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(lucide_svg("layers", 15.0).text_color(pal.text_secondary))
                                    .child(
                                        div()
                                            .text_size(px(13.8))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("技术栈与开源组件矩阵"),
                                    )
                                    .child(status_pill(pal.text_muted, "4 梯队 · 16 核心组件", pal)),
                            )
                            .child(
                                std_button(
                                    "about-toggle-stack",
                                    if stack_open { "收起矩阵" } else { "展开查看" },
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon(if stack_open {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let cur = this.ui_flags.get("about_stack_open").copied().unwrap_or(false);
                                    this.ui_flags.insert("about_stack_open".into(), !cur);
                                    cx.notify();
                                })),
                            ),
                    )
                    .when(stack_open, |card| {
                        let tiers: &[(&str, &[(&str, &str)])] = &[
                            (
                                "一、原生系统与图形底座",
                                &[
                                    ("C++20", "核心微内核与零开销钩子"),
                                    ("Win32 / DWM", "无边框原生窗口与硬件圆角"),
                                    ("Direct2D / DirectWrite", "高分屏矢量画布与贴图渲染"),
                                    ("Windows Graphics Capture", "低延迟演播室录屏采集"),
                                ],
                            ),
                            (
                                "二、现代原生界面与存储",
                                &[
                                    ("Rust", "内存安全原生宿主与扩展工具"),
                                    ("GPUI 0.3.0", "GPU 加速原生设置与极速秒搜"),
                                    ("Slint", "极轻独立 To Do 与看图界面"),
                                    ("SQLite WAL", "高并发剪贴板、历史与待办存储"),
                                ],
                            ),
                            (
                                "三、离线 AI 与视觉引擎",
                                &[
                                    ("PP-OCRv6", "高精度离线多语种文字识别"),
                                    ("ONNX Runtime", "跨硬件本地模型推理引擎"),
                                    ("DirectML", "Windows 通用 GPU 硬件推理加速"),
                                    ("MI-GAN", "离线高质量图像智能消除修复"),
                                ],
                            ),
                            (
                                "四、构建分发与安全签名",
                                &[
                                    ("CMake / Cargo", "x64 与 ARM64 双架构统一构建"),
                                    ("Inno Setup", "零系统污染轻量安装包引擎"),
                                    ("Lucide Icons", "100% 矢量化 24px 视觉体系"),
                                    ("SignPath Foundation", "开源项目免费可信代码签名"),
                                ],
                            ),
                        ];
                        card.child(flat_divider(pal)).child(
                            v_flex()
                                .gap(px(10.0))
                                .children(tiers.iter().map(|(tier_name, items)| {
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(12.2))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(*tier_name),
                                        )
                                        .child(h_flex().gap(px(6.0)).flex_wrap().children(items.iter().map(
                                            |(name, role)| {
                                                h_flex()
                                                    .px(px(9.0))
                                                    .py(px(4.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.surface_elevated)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(*name),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.8))
                                                            .text_color(pal.text_muted)
                                                            .child(*role),
                                                    )
                                            },
                                        )))
                                })),
                        )
                    }),
            )
            // 6. 法定版权声明与 SignPath.io / SignPath Foundation 免费代码签名致谢页脚
            .child(
                elevated_card(pal)
                    .p(px(15.0))
                    .gap(px(8.0))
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
                                    .child(lucide_svg("shield", 14.5).text_color(pal.success))
                                    .child(
                                        div()
                                            .text_size(px(12.4))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child("免费开源代码签名由 SignPath.io 提供，证书由 SignPath Foundation 签发"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(
                                        std_button("about-signpath-io", "SignPath.io", BTN_H_COMPACT)
                                            .ghost()
                                            .icon(t3k_btn_icon("external-link"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.openUrl",
                                                    json!({ "url": "https://signpath.io" }),
                                                    "已在浏览器打开 SignPath.io".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("about-signpath-org", "SignPath Foundation", BTN_H_COMPACT)
                                            .ghost()
                                            .icon(t3k_btn_icon("external-link"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.openUrl",
                                                    json!({ "url": "https://signpath.org" }),
                                                    "已在浏览器打开 SignPath Foundation".into(),
                                                    cx,
                                                );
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
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors · GPL-3.0 License"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.8))
                                    .text_color(pal.text_muted)
                                    .child("Crafted with Quiet Precision for Windows"),
                            ),
                    ),
            )
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// 纯算法与 GPUI 原生矢量绘图辅助模块（按键统计 / 公历零补齐 / 单调曲线面积图 / 矢量火焰）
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

#[derive(Clone)]
struct TrendBarPoint {
    axis_label: String,
    tooltip_title: String,
    keys: u64,
    clicks: u64,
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
    KeyCapSpec {
        label,
        full_name,
        vks,
        units,
    }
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

/// 使用 GPUI 原生 Canvas + PathBuilder 绘制高分屏锐利矢量火焰轮廓（零缺失资产、零 Emoji）
fn flame_vector_icon(size_px: f32, color: Hsla) -> impl IntoElement {
    canvas(
        |_bounds, _w, _cx| (),
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width).max(1.0);
            let h = f32::from(bounds.size.height).max(1.0);
            let p = |nx: f32, ny: f32| point(px(x0 + nx * w), px(y0 + ny * h));

            let mut pb = PathBuilder::fill();
            pb.move_to(p(0.50, 0.06));
            pb.cubic_bezier_to(p(0.84, 0.62), p(0.68, 0.24), p(0.86, 0.42));
            pb.cubic_bezier_to(p(0.50, 0.96), p(0.82, 0.84), p(0.68, 0.96));
            pb.cubic_bezier_to(p(0.16, 0.62), p(0.30, 0.96), p(0.16, 0.82));
            pb.cubic_bezier_to(p(0.38, 0.34), p(0.16, 0.46), p(0.28, 0.36));
            pb.cubic_bezier_to(p(0.50, 0.06), p(0.38, 0.24), p(0.42, 0.14));
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(size_px))
    .flex_shrink_0()
}

/// GPUI 原生 Canvas + Fritsch-Carlson 单调三次贝塞尔平滑面积曲线图（4 档 Y 轴网格 + 交互 Tooltip）
fn render_smooth_area_chart(
    points: &[TrendBarPoint],
    trend_peak: u64,
    pal: GpuiPalette,
) -> gpui_kit::AnyElement {
    if points.is_empty() {
        return div()
            .h(px(184.0))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.2))
            .text_color(pal.text_muted)
            .child("暂无历史趋势样本，日常使用后将自动按日汇总")
            .into_any_element();
    }

    let y_max = compute_nice_axis_max(trend_peak);
    let y_ticks: [u64; 4] = [y_max, (y_max * 2) / 3, y_max / 3, 0];
    let n = points.len();
    let label_step = if n <= 12 {
        1
    } else if n <= 22 {
        2
    } else {
        4
    };

    let ratios: Vec<f32> = points
        .iter()
        .map(|p| (p.keys as f32 / y_max.max(1) as f32).clamp(0.0, 1.0))
        .collect();
    let peak_idx = if trend_peak > 0 {
        points.iter().position(|p| p.keys == trend_peak)
    } else {
        None
    };

    let stroke_col = pal.accent;
    let fill_top = hex_alpha(pal.accent_hex, if pal.dark { 0x52 } else { 0x3D });
    let fill_bot = hex_alpha(pal.accent_hex, 0x04);
    let grid_col = pal.divider;
    let surface_dot = pal.surface_bg;
    let peak_halo = hex_alpha(0xEA580C, 0x45);
    let peak_col = Hsla::from(rgb(0xEA580C));

    let chart_canvas = canvas(
        |_bounds, _w, _cx| (),
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width).max(8.0);
            let h = f32::from(bounds.size.height).max(8.0);
            let pad_top = 12.0f32;
            let pad_bot = 8.0f32;
            let usable_h = (h - pad_top - pad_bot).max(8.0);
            let pad_x = if n <= 1 { w * 0.5 } else { (w / (n as f32 * 2.0)).clamp(6.0, 22.0) };
            let usable_w = (w - pad_x * 2.0).max(1.0);

            // 1. 4 档水平参考网格线 (0% / 33% / 66% / 100%)
            for g in 0..4 {
                let gy = y0 + pad_top + (g as f32 / 3.0) * usable_h;
                window.paint_quad(fill(
                    Bounds::new(point(px(x0), px(gy)), size(px(w), px(1.0))),
                    grid_col,
                ));
            }

            let coords: Vec<(f32, f32)> = ratios
                .iter()
                .enumerate()
                .map(|(i, &r)| {
                    let cx = if n == 1 {
                        x0 + w * 0.5
                    } else {
                        x0 + pad_x + (i as f32 / (n - 1) as f32) * usable_w
                    };
                    let cy = y0 + pad_top + (1.0 - r) * usable_h;
                    (cx, cy)
                })
                .collect();

            let base_y = y0 + pad_top + usable_h;

            if coords.len() >= 2 {
                // 2. Fritsch-Carlson 单调三次样条切线计算（防止曲线过冲下穿 X 轴）
                let m = coords.len();
                let mut deltas = vec![0.0f32; m - 1];
                let mut h_dx = vec![1.0f32; m - 1];
                for i in 0..(m - 1) {
                    let dx = (coords[i + 1].0 - coords[i].0).max(1e-3);
                    h_dx[i] = dx;
                    deltas[i] = (coords[i + 1].1 - coords[i].1) / dx;
                }
                let mut tangents = vec![0.0f32; m];
                tangents[0] = deltas[0];
                tangents[m - 1] = deltas[m - 2];
                for i in 1..(m - 1) {
                    if deltas[i - 1] * deltas[i] <= 0.0 {
                        tangents[i] = 0.0;
                    } else {
                        tangents[i] = 0.5 * (deltas[i - 1] + deltas[i]);
                    }
                }
                for i in 0..(m - 1) {
                    let d = deltas[i];
                    if d.abs() < 1e-6 {
                        tangents[i] = 0.0;
                        tangents[i + 1] = 0.0;
                    } else {
                        let alpha = tangents[i] / d;
                        let beta = tangents[i + 1] / d;
                        let sq = alpha * alpha + beta * beta;
                        if sq > 9.0 {
                            let tau = 3.0 / sq.sqrt();
                            tangents[i] = tau * alpha * d;
                            tangents[i + 1] = tau * beta * d;
                        }
                    }
                }

                // 3. 渐变面积填充路径
                let mut area = PathBuilder::fill();
                area.move_to(point(px(coords[0].0), px(base_y)));
                area.line_to(point(px(coords[0].0), px(coords[0].1)));
                for i in 0..(m - 1) {
                    let dx = h_dx[i];
                    let c1x = coords[i].0 + dx / 3.0;
                    let c1y = (coords[i].1 + tangents[i] * dx / 3.0).clamp(y0 + pad_top, base_y);
                    let c2x = coords[i + 1].0 - dx / 3.0;
                    let c2y = (coords[i + 1].1 - tangents[i + 1] * dx / 3.0).clamp(y0 + pad_top, base_y);
                    area.cubic_bezier_to(
                        point(px(coords[i + 1].0), px(coords[i + 1].1)),
                        point(px(c1x), px(c1y)),
                        point(px(c2x), px(c2y)),
                    );
                }
                area.line_to(point(px(coords[m - 1].0), px(base_y)));
                area.close();
                if let Ok(path) = area.build() {
                    window.paint_path(
                        path,
                        linear_gradient(
                            180.0,
                            linear_color_stop(fill_top, 0.0),
                            linear_color_stop(fill_bot, 1.0),
                        ),
                    );
                }

                // 4. 主趋势平滑曲线描边
                let mut stroke = PathBuilder::stroke(px(2.2));
                stroke.move_to(point(px(coords[0].0), px(coords[0].1)));
                for i in 0..(m - 1) {
                    let dx = h_dx[i];
                    let c1x = coords[i].0 + dx / 3.0;
                    let c1y = (coords[i].1 + tangents[i] * dx / 3.0).clamp(y0 + pad_top, base_y);
                    let c2x = coords[i + 1].0 - dx / 3.0;
                    let c2y = (coords[i + 1].1 - tangents[i + 1] * dx / 3.0).clamp(y0 + pad_top, base_y);
                    stroke.cubic_bezier_to(
                        point(px(coords[i + 1].0), px(coords[i + 1].1)),
                        point(px(c1x), px(c1y)),
                        point(px(c2x), px(c2y)),
                    );
                }
                if let Ok(path) = stroke.build() {
                    window.paint_path(path, stroke_col);
                }
            }

            // 5. 数据节点圆点（峰值节点绘制醒目双环）
            for (i, &(cx, cy)) in coords.iter().enumerate() {
                let is_peak = peak_idx == Some(i);
                if is_peak {
                    let r_halo = 7.0f32;
                    window.paint_quad(
                        fill(
                            Bounds::new(point(px(cx - r_halo), px(cy - r_halo)), size(px(r_halo * 2.0), px(r_halo * 2.0))),
                            peak_halo,
                        )
                        .corner_radii(px(r_halo)),
                    );
                    let r_out = 4.2f32;
                    window.paint_quad(
                        fill(
                            Bounds::new(point(px(cx - r_out), px(cy - r_out)), size(px(r_out * 2.0), px(r_out * 2.0))),
                            peak_col,
                        )
                        .corner_radii(px(r_out)),
                    );
                    let r_in = 1.8f32;
                    window.paint_quad(
                        fill(
                            Bounds::new(point(px(cx - r_in), px(cy - r_in)), size(px(r_in * 2.0), px(r_in * 2.0))),
                            surface_dot,
                        )
                        .corner_radii(px(r_in)),
                    );
                } else if n <= 16 || ratios[i] > 0.0 {
                    let r_out = if n <= 12 { 3.2f32 } else { 2.2f32 };
                    window.paint_quad(
                        fill(
                            Bounds::new(point(px(cx - r_out), px(cy - r_out)), size(px(r_out * 2.0), px(r_out * 2.0))),
                            stroke_col,
                        )
                        .corner_radii(px(r_out)),
                    );
                    if n <= 12 {
                        let r_in = 1.4f32;
                        window.paint_quad(
                            fill(
                                Bounds::new(point(px(cx - r_in), px(cy - r_in)), size(px(r_in * 2.0), px(r_in * 2.0))),
                                surface_dot,
                            )
                            .corner_radii(px(r_in)),
                        );
                    }
                }
            }
        },
    )
    .size_full();

    v_flex()
        .gap(px(6.0))
        .child(
            h_flex()
                .h(px(156.0))
                .w_full()
                .gap(px(8.0))
                .items_stretch()
                // 左侧 4 档 Y 轴刻度标签
                .child(
                    v_flex()
                        .w(px(40.0))
                        .h_full()
                        .py(px(6.0))
                        .justify_between()
                        .items_end()
                        .children(y_ticks.into_iter().map(|val| {
                            div()
                                .text_size(px(11.8))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(format_compact_axis(val))
                        })),
                )
                // 右侧平滑面积画布 + 顶层透明交互列（悬停 Tooltip + 峰值标记）
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .h_full()
                        .child(chart_canvas)
                        .child(
                            h_flex()
                                .absolute()
                                .inset_0()
                                .size_full()
                                .children(points.iter().enumerate().map(|(idx, pt)| {
                                    let is_peak = peak_idx == Some(idx);
                                    let tip = format!(
                                        "{} · 敲击 {} 次 · 点击 {} 次{}",
                                        pt.tooltip_title,
                                        format_thousands(pt.keys),
                                        format_thousands(pt.clicks),
                                        if is_peak { " · 周期峰值" } else { "" }
                                    );
                                    div()
                                        .id(SharedString::from(format!("stats-curve-hit-{idx}")))
                                        .flex_1()
                                        .h_full()
                                        .cursor_pointer()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_start()
                                        .hover(move |s| s.bg(hex_alpha(pal.accent_hex, 0x10)))
                                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                        .when(is_peak, |col| {
                                            col.child(
                                                div()
                                                    .mt(px(1.0))
                                                    .px(px(5.0))
                                                    .py(px(0.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(hex_alpha(0xEA580C, if pal.dark { 0x35 } else { 0x1E }))
                                                    .text_size(px(11.8))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(Hsla::from(rgb(0xEA580C)))
                                                    .child(format_compact_axis(pt.keys)),
                                            )
                                        })
                                })),
                        ),
                ),
        )
        // 底部防重叠 X 轴刻度标签栏
        .child(
            h_flex()
                .pl(px(48.0))
                .w_full()
                .children(points.iter().enumerate().map(|(idx, pt)| {
                    let is_peak = peak_idx == Some(idx);
                    let show_label = idx == 0
                        || idx + 1 == n
                        || (idx % label_step == 0 && (n - 1 - idx) >= (label_step / 2).max(1));
                    div()
                        .flex_1()
                        .text_center()
                        .text_size(px(11.8))
                        .font_weight(if is_peak { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                        .text_color(if is_peak { pal.text_primary } else { pal.text_muted })
                        .child(if show_label {
                            pt.axis_label.clone()
                        } else {
                            String::new()
                        })
                })),
        )
        .into_any_element()
}

fn compute_nice_axis_max(peak: u64) -> u64 {
    if peak == 0 {
        return 100;
    }
    let exp = (peak as f64).log10().floor().max(0.0);
    let base = 10f64.powf(exp);
    let frac = peak as f64 / base;
    let nice = if frac <= 1.2 {
        1.2
    } else if frac <= 1.5 {
        1.5
    } else if frac <= 2.0 {
        2.0
    } else if frac <= 3.0 {
        3.0
    } else if frac <= 5.0 {
        5.0
    } else if frac <= 7.5 {
        7.5
    } else {
        10.0
    };
    ((nice * base).ceil() as u64).max(peak).max(3)
}

fn format_compact_axis(n: u64) -> String {
    if n >= 1_000_000 {
        let v = n as f64 / 1_000_000.0;
        if v >= 10.0 {
            format!("{v:.0}M")
        } else {
            format!("{v:.1}M")
        }
    } else if n >= 1_000 {
        let v = n as f64 / 1_000.0;
        if v >= 100.0 {
            format!("{v:.0}k")
        } else {
            format!("{v:.1}k")
        }
    } else {
        n.to_string()
    }
}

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

// ── 纯 Rust 公历日期运算（Howard Hinnant Civil Calendar 算法，零外部依赖） ──

fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(y) { 29 } else { 28 },
        _ => 30,
    }
}

fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = y as i64 - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m64 = m as u64;
    let doy = (153 * (if m64 > 2 { m64 - 3 } else { m64 + 9 }) + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32, d as u32)
}

fn parse_ymd(s: &str) -> Option<(i32, u32, u32)> {
    let bytes = s.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let y = s.get(0..4)?.parse::<i32>().ok()?;
    let m = s.get(5..7)?.parse::<u32>().ok()?;
    let d = s.get(8..10)?.parse::<u32>().ok()?;
    if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    Some((y, m, d))
}

fn format_ymd(y: i32, m: u32, d: u32) -> String {
    format!("{y:04}-{m:02}-{d:02}")
}

fn local_anchor_ymd(history: &[Value], today: &Value) -> (i32, u32, u32) {
    if let Some(s) = today.get("date").and_then(Value::as_str) {
        if let Some(ymd) = parse_ymd(s) {
            return ymd;
        }
    }
    // 使用当前系统时间（按东八区合理偏移或取历史最大日期作为基准）
    let sys_days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_secs() as i64 + 8 * 3600) / 86_400)
        .unwrap_or(0);
    let sys_ymd = civil_from_days(sys_days);
    if let Some(last_s) = history.last().and_then(|d| d.get("date").and_then(Value::as_str)) {
        if let Some(last_ymd) = parse_ymd(last_s) {
            if days_from_civil(last_ymd.0, last_ymd.1, last_ymd.2)
                > days_from_civil(sys_ymd.0, sys_ymd.1, sys_ymd.2)
            {
                return last_ymd;
            }
        }
    }
    sys_ymd
}

/// 严格按自然日历补齐零敲击缺口，并返回 `(数据点序列, 用于计算真实日均的自然天数)`
fn build_trend_series_calendar_filled(
    history: &[Value],
    today: &Value,
    range: &str,
) -> (Vec<TrendBarPoint>, u64) {
    let read_pair = |day: &Value| -> (u64, u64) {
        let k = day
            .get("totalKeys")
            .or_else(|| day.get("keyCount"))
            .or_else(|| day.get("totalKeystrokes"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let c = day.get("leftClicks").and_then(Value::as_u64).unwrap_or(0)
            + day.get("rightClicks").and_then(Value::as_u64).unwrap_or(0);
        (k, c)
    };

    let (ay, am, ad) = local_anchor_ymd(history, today);
    let anchor_str = format_ymd(ay, am, ad);

    // 将历史与今日合并为 YYYY-MM-DD -> (keys, clicks) 字典
    let mut by_date: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for day in history {
        if let Some(dstr) = day.get("date").and_then(Value::as_str) {
            if dstr.len() >= 10 {
                by_date.insert(dstr[..10].to_string(), read_pair(day));
            }
        }
    }
    let (tk, tc) = read_pair(today);
    if tk > 0 || tc > 0 {
        let entry = by_date.entry(anchor_str).or_insert((0, 0));
        entry.0 = entry.0.max(tk);
        entry.1 = entry.1.max(tc);
    }

    if range == "year" {
        let mut by_month: HashMap<u32, (u64, u64)> = HashMap::new();
        for (dstr, &(k, c)) in &by_date {
            if let Some((y, m, _)) = parse_ymd(dstr) {
                if y == ay {
                    let slot = by_month.entry(m).or_insert((0, 0));
                    slot.0 = slot.0.saturating_add(k);
                    slot.1 = slot.1.saturating_add(c);
                }
            }
        }
        let mut pts = Vec::with_capacity(12);
        for m in 1..=12u32 {
            let (k, c) = by_month.get(&m).copied().unwrap_or((0, 0));
            pts.push(TrendBarPoint {
                axis_label: format!("{m}月"),
                tooltip_title: format!("{ay:04}-{m:02}"),
                keys: k,
                clicks: c,
            });
        }
        let jan1 = days_from_civil(ay, 1, 1);
        let cur = days_from_civil(ay, am, ad);
        let elapsed_days = (cur - jan1 + 1).max(1) as u64;
        return (pts, elapsed_days);
    }

    if range == "month" {
        let mut pts = Vec::with_capacity(ad as usize);
        for d in 1..=ad {
            let key = format_ymd(ay, am, d);
            let (k, c) = by_date.get(&key).copied().unwrap_or((0, 0));
            pts.push(TrendBarPoint {
                axis_label: format!("{d}"),
                tooltip_title: key,
                keys: k,
                clicks: c,
            });
        }
        return (pts, (ad as u64).max(1));
    }

    // today / 7d：严格补齐截至锚定日的连续 7 个自然日
    let end_day = days_from_civil(ay, am, ad);
    let mut pts = Vec::with_capacity(7);
    for offset in (0..7i64).rev() {
        let (y, m, d) = civil_from_days(end_day - offset);
        let key = format_ymd(y, m, d);
        let (k, c) = by_date.get(&key).copied().unwrap_or((0, 0));
        pts.push(TrendBarPoint {
            axis_label: format!("{m:02}-{d:02}"),
            tooltip_title: key,
            keys: k,
            clicks: c,
        });
    }
    (pts, 7)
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
        let fg = if pal.dark {
            Hsla::from(rgb(0xE0F2FE))
        } else {
            Hsla::from(rgb(0x0C4A6E))
        };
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
