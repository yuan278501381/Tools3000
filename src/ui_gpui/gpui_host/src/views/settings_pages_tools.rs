// ─────────────────────────────────────────────────────────────────────────────
// settings_pages_tools.rs — 17 大效率工具专属工作台
//
// 覆盖页面：
//   todo / capture / history / ocr / clipboard / gesture / hotcorner /
//   text_expander / window_manager / keyboard_remapper / search /
//   dialog_enhancer / file_locksmith / picasa_viewer / keycast / spotlight / remote_boost
//
// 全部 17 页严格对接真实 C++ IPC 与本地 WAL 存储，0 占位空屏、0 Emoji、0 压扁按钮。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::Ordering;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, Disableable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, px, rgb, Context, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::write_dotted_value;
use tools3000_todo_engine::{LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED};

use super::{
    canonical_wm_action, default_demo_snap_layouts, extract_snap_layouts_array, flat_trash_button,
    format_bytes_human, icon_button, metric_tile, parse_hex_color, resolve_snap_layout_zones,
    selectable_chip, std_button, t3k_btn_icon, SettingsAppView, SnapLayoutModel,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    elevated_card, flat_divider, floating_shadows, friendly_backend_error, gradient_hero_card,
    kbd_cap, kbd_combo, pulsing_status_pill, section_heading, segmented_item, segmented_track,
    status_pill, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL,
};

/// 快捷短语 15 枚动态宏速查定义
const TEXT_EXPANDER_MACROS: &[(&str, &str)] = &[
    ("{{date}}", "当前日期"),
    ("{{time}}", "当前时间"),
    ("{{datetime}}", "日期时间"),
    ("{{year}}", "年份"),
    ("{{month}}", "月份"),
    ("{{day}}", "日期"),
    ("{{weekday}}", "星期"),
    ("{{iso_date}}", "ISO 日期"),
    ("{{timestamp}}", "时间戳"),
    ("{{clipboard}}", "剪贴板文本"),
    ("{{cursor}}", "展开后光标落点"),
    ("{{uuid}}", "随机 UUID"),
    ("{{user}}", "当前用户名"),
    ("{{host}}", "主机名"),
    ("{{random4}}", "4 位随机数"),
];

/// 鼠标手势 17 项真实触发器清单（100% 对齐 C++ GestureProfile::triggerStates 协议）
const GESTURE_TRIGGER_SPECS: &[(&str, &str, &str)] = &[
    ("right", "右键拖拽手势", "按键触发"),
    ("middle", "中键拖拽手势", "按键触发"),
    ("xbutton1", "侧键 X1 拖拽手势", "按键触发"),
    ("xbutton2", "侧键 X2 拖拽手势", "按键触发"),
    ("left", "左键拖拽手势", "按键触发"),
    ("edge_top_slide", "屏幕上边缘滑动", "边缘滑动"),
    ("edge_bottom_slide", "屏幕下边缘滑动", "边缘滑动"),
    ("edge_left_slide", "屏幕左边缘滑动", "边缘滑动"),
    ("edge_right_slide", "屏幕右边缘滑动", "边缘滑动"),
    ("edge_top_wheel", "屏幕上边缘滚轮", "边缘滚轮"),
    ("edge_bottom_wheel", "屏幕下边缘滚轮", "边缘滚轮"),
    ("edge_left_wheel", "屏幕左边缘滚轮", "边缘滚轮"),
    ("edge_right_wheel", "屏幕右边缘滚轮", "边缘滚轮"),
    ("edge_top_middle_click", "屏幕上边缘中键单击", "边缘中键"),
    ("edge_bottom_middle_click", "屏幕下边缘中键单击", "边缘中键"),
    ("edge_left_middle_click", "屏幕左边缘中键单击", "边缘中键"),
    ("edge_right_middle_click", "屏幕右边缘中键单击", "边缘中键"),
];

/// 屏幕触发角内置动作预设（100% 精确对齐 C++ BuiltinCommandBus.h 整型枚举值）
const HOTCORNER_PRESETS: &[(&str, &str)] = &[
    ("", "禁用（无动作）"),
    ("10", "区域截图与标注"),
    ("16", "全局快速搜索"),
    ("31", "划词翻译"),
    ("53", "框选区域离线 OCR"),
    ("54", "框选区域原位译图"),
    ("11", "开始/停止屏幕录制"),
    ("18", "剪贴板贴图"),
    ("5", "显示桌面 (Win+D)"),
    ("7", "任务视图 (Win+Tab)"),
    ("8", "锁定屏幕"),
    ("52", "唤起上下文超级面板"),
    ("56", "打开待办中心 (To Do)"),
    ("37", "窗口快速切换器"),
    ("47", "显示开始菜单"),
    ("24", "系统静音切换"),
];

/// 屏幕触发角高频自定义组合键快捷预设
const HOTCORNER_QUICK_HOTKEYS: &[(&str, &str)] = &[
    ("Win", "开始菜单"),
    ("Win+Tab", "任务视图"),
    ("Win+D", "显示桌面"),
    ("Win+E", "资源管理器"),
    ("Ctrl+Shift+Escape", "任务管理器"),
];

/// 高频内置命令快捷选择矩阵（索引严格对应 BuiltinCommandBus.h 0..=56）
const QUICK_BUILTIN_COMMANDS: &[(i64, &str)] = &[
    (10, "区域截图"),
    (16, "全局秒搜"),
    (31, "划词翻译"),
    (53, "框选 OCR"),
    (54, "框选译图"),
    (52, "超级面板"),
    (11, "开始/停止录屏"),
    (18, "剪贴板贴图"),
    (56, "待办中心"),
    (13, "窗口置顶"),
    (3, "最小化窗口"),
    (2, "最大化/还原"),
    (0, "关闭窗口"),
    (36, "收纳到托盘"),
    (37, "窗口速切器"),
    (39, "切换分屏布局"),
    (40, "启动工作区"),
    (5, "显示桌面"),
    (7, "任务视图"),
    (8, "锁定屏幕"),
    (25, "上一虚拟桌面"),
    (26, "下一虚拟桌面"),
    (24, "系统静音"),
    (46, "静音当前应用"),
    (48, "回到顶部"),
    (49, "滚到底部"),
    (50, "当前应用免打扰"),
    (51, "原位翻译替换"),
];

/// 全量 BuiltinCommand (0..=56) 中文名称单一事实源（逐项核实自 BuiltinCommandBus.h）
fn builtin_command_label(idx: i64) -> &'static str {
    match idx {
        0 => "关闭窗口",
        1 => "关闭标签页",
        2 => "最大化/还原窗口",
        3 => "最小化当前窗口",
        4 => "还原窗口",
        5 => "显示桌面 (Win+D)",
        6 => "切换虚拟桌面",
        7 => "任务视图 (Win+Tab)",
        8 => "锁定屏幕",
        9 => "暂停/恢复鼠标手势",
        10 => "区域截图与标注",
        11 => "开始/停止屏幕录制",
        12 => "恢复最近关闭的标签页",
        13 => "窗口置顶切换",
        14 => "窗口透明度切换",
        15 => "选中文本网页搜索",
        16 => "全局快速搜索",
        17 => "保留命令槽位",
        18 => "剪贴板贴图",
        19 => "下一曲",
        20 => "上一曲",
        21 => "播放/暂停媒体",
        22 => "系统音量加",
        23 => "系统音量减",
        24 => "系统静音切换",
        25 => "上一个虚拟桌面",
        26 => "下一个虚拟桌面",
        27 => "Delete 键",
        28 => "Backspace 键",
        29 => "调高屏幕亮度",
        30 => "调低屏幕亮度",
        31 => "划词翻译",
        32 => "移至下一个分区",
        33 => "移至上一个分区",
        34 => "脱离分区恢复大小",
        35 => "移至下一台显示器",
        36 => "最小化到系统托盘",
        37 => "窗口快速切换器",
        38 => "打开分屏布局管理器",
        39 => "切换指定分屏布局",
        40 => "一键启动桌面工作区",
        41 => "工作区捕获摆拍",
        42 => "还原全部托盘窗口",
        43 => "找回越界离屏窗口",
        44 => "当前应用音量加",
        45 => "当前应用音量减",
        46 => "静音当前应用",
        47 => "显示开始菜单",
        48 => "回到顶部",
        49 => "滚动到底部",
        50 => "当前应用加入手势免打扰",
        51 => "原位翻译替换选中文本",
        52 => "唤起上下文超级面板",
        53 => "框选区域离线 OCR",
        54 => "框选区域原位译图",
        55 => "执行指定动作流",
        56 => "打开待办中心 (To Do)",
        _ => "未知内置命令",
    }
}

/// 标准化进程名（去引号与目录前缀，小写归一）
fn normalize_exe_name(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = &s[1..s.len() - 1];
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = &s[pos + 1..];
    }
    s.trim().to_ascii_lowercase()
}

/// 从 `window.getOpenWindows` 返回中去重提取运行中应用进程列表
fn unique_running_processes(open_windows: &[Value]) -> Vec<(String, String)> {
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<(String, String)> = Vec::new();
    for w in open_windows {
        let raw_proc = w
            .get("processName")
            .or_else(|| w.get("exeName"))
            .or_else(|| w.get("exe"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let proc_norm = normalize_exe_name(raw_proc);
        if proc_norm.is_empty()
            || proc_norm == "tools3000.exe"
            || proc_norm == "tools3000_gpuihost.exe"
            || proc_norm == "tools3000_windowkit.exe"
        {
            continue;
        }
        if seen.iter().any(|x| x == &proc_norm) {
            continue;
        }
        let title = w
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        seen.push(proc_norm.clone());
        out.push((proc_norm, title));
        if out.len() >= 14 {
            break;
        }
    }
    out
}

/// 解析手势编码为 (屏幕边缘, 触发按键, 修饰键列表, 裸方向编码大写)
fn parse_gesture_code_parts(code: &str) -> (Option<&'static str>, &'static str, Vec<&'static str>, String) {
    let mut upper = code.trim().to_ascii_uppercase();
    let mut edge: Option<&'static str> = None;
    let mut btn: &'static str = "right";
    let mut mods: Vec<&'static str> = Vec::new();

    loop {
        if let Some(rest) = upper.strip_prefix("TOPEDGE+") {
            edge = Some("top");
            upper = rest.to_string();
        } else if let Some(rest) = upper.strip_prefix("BOTTOMEDGE+") {
            edge = Some("bottom");
            upper = rest.to_string();
        } else if let Some(rest) = upper.strip_prefix("LEFTEDGE+") {
            edge = Some("left");
            upper = rest.to_string();
        } else if let Some(rest) = upper.strip_prefix("RIGHTEDGE+") {
            edge = Some("right");
            upper = rest.to_string();
        } else if let Some(rest) = upper.strip_prefix("CTRL+") {
            if !mods.contains(&"Ctrl") {
                mods.push("Ctrl");
            }
            upper = rest.to_string();
        } else if let Some(rest) = upper.strip_prefix("ALT+") {
            if !mods.contains(&"Alt") {
                mods.push("Alt");
            }
            upper = rest.to_string();
        } else if let Some(rest) = upper.strip_prefix("SHIFT+") {
            if !mods.contains(&"Shift") {
                mods.push("Shift");
            }
            upper = rest.to_string();
        } else if let Some(rest) = upper.strip_prefix("MIDDLE+") {
            btn = "middle";
            upper = rest.to_string();
        } else if let Some(rest) = upper
            .strip_prefix("XBUTTON1+")
            .or_else(|| upper.strip_prefix("SIDE1+"))
            .or_else(|| upper.strip_prefix("X1+"))
        {
            btn = "x1";
            upper = rest.to_string();
        } else if let Some(rest) = upper
            .strip_prefix("XBUTTON2+")
            .or_else(|| upper.strip_prefix("SIDE2+"))
            .or_else(|| upper.strip_prefix("X2+"))
        {
            btn = "x2";
            upper = rest.to_string();
        } else if let Some(rest) = upper.strip_prefix("LEFT+") {
            btn = "left";
            upper = rest.to_string();
        } else if let Some(rest) = upper
            .strip_prefix("RIGHT+")
            .or_else(|| upper.strip_prefix("RBUTTON+"))
        {
            btn = "right";
            upper = rest.to_string();
        } else {
            break;
        }
    }

    (edge, btn, mods, upper)
}

/// 将手势编码美化为 (前缀徽章文本, 可视方向箭头轨迹) — 零彩色 Emoji
fn format_gesture_code_pretty(code: &str) -> (String, String) {
    let (edge, btn, mods, bare) = parse_gesture_code_parts(code);
    let mut prefix_parts: Vec<&'static str> = Vec::new();
    if let Some(e) = edge {
        prefix_parts.push(match e {
            "top" => "上边缘",
            "bottom" => "下边缘",
            "left" => "左边缘",
            "right" => "右边缘",
            _ => "边缘",
        });
    }
    for m in mods {
        prefix_parts.push(m);
    }
    match btn {
        "middle" => prefix_parts.push("中键"),
        "x1" => prefix_parts.push("侧键X1"),
        "x2" => prefix_parts.push("侧键X2"),
        "left" => prefix_parts.push("左键"),
        _ => {}
    }

    let track = if bare.is_empty() {
        "未设置".to_string()
    } else if bare == "WHEELUP" {
        "滚轮上".to_string()
    } else if bare == "WHEELDOWN" {
        "滚轮下".to_string()
    } else if bare == "CLICK" {
        "单击".to_string()
    } else {
        bare.split('-')
            .filter(|seg| !seg.is_empty())
            .map(|seg| match seg {
                "U" => "↑",
                "D" => "↓",
                "L" => "←",
                "R" => "→",
                "UL" | "LU" => "↖",
                "UR" | "RU" => "↗",
                "DL" | "LD" => "↙",
                "DR" | "RD" => "↘",
                "WHEELUP" => "滚轮上",
                "WHEELDOWN" => "滚轮下",
                "CLICK" => "单击",
                other => other,
            })
            .collect::<Vec<_>>()
            .join(" ")
    };

    (prefix_parts.join(" + "), track)
}

/// 判断手势编码是否命中分类筛选 ("all" | "right" | "middle" | "xbutton" | "edge" | "wheel")
fn gesture_mapping_matches_category(code: &str, cat: &str) -> bool {
    if cat == "all" {
        return true;
    }
    let (edge, btn, _mods, bare) = parse_gesture_code_parts(code);
    match cat {
        "wheel" => bare == "WHEELUP" || bare == "WHEELDOWN",
        "edge" => edge.is_some(),
        "middle" => btn == "middle",
        "xbutton" => btn == "x1" || btn == "x2",
        "right" => edge.is_none() && btn == "right" && bare != "WHEELUP" && bare != "WHEELDOWN",
        _ => true,
    }
}

/// 推导手势编码依赖的 C++ 触发器键名
fn gesture_required_trigger_key(code: &str) -> &'static str {
    let (edge, btn, _mods, bare) = parse_gesture_code_parts(code);
    if let Some(e) = edge {
        let is_wheel = bare == "WHEELUP" || bare == "WHEELDOWN";
        let is_mclick = bare == "CLICK" && btn == "middle";
        return match (e, is_wheel, is_mclick) {
            ("top", true, _) => "edge_top_wheel",
            ("bottom", true, _) => "edge_bottom_wheel",
            ("left", true, _) => "edge_left_wheel",
            ("right", true, _) => "edge_right_wheel",
            ("top", false, true) => "edge_top_middle_click",
            ("bottom", false, true) => "edge_bottom_middle_click",
            ("left", false, true) => "edge_left_middle_click",
            ("right", false, true) => "edge_right_middle_click",
            ("top", false, false) => "edge_top_slide",
            ("bottom", false, false) => "edge_bottom_slide",
            ("left", false, false) => "edge_left_slide",
            _ => "edge_right_slide",
        };
    }
    match btn {
        "middle" => "middle",
        "x1" => "xbutton1",
        "x2" => "xbutton2",
        "left" => "left",
        _ => "right",
    }
}

/// 解析触发器在当前 Profile 下的真实生效开关状态 (tri-state: enabled / disabled / default)
fn resolve_trigger_effective_enabled(profile: Option<&Value>, tid: &str, mappings: &[Value]) -> (bool, &'static str) {
    let raw = profile
        .and_then(|p| p.pointer(&format!("/triggerStates/{tid}")))
        .and_then(Value::as_str)
        .unwrap_or("default");
    match raw {
        "enabled" => (true, "手动启用"),
        "disabled" => (false, "已禁用"),
        _ => {
            let active = tid == "right"
                || mappings.iter().any(|m| {
                    m.get("enabled").and_then(Value::as_bool).unwrap_or(true)
                        && m.get("gestureCode")
                            .and_then(Value::as_str)
                            .map(|c| gesture_required_trigger_key(c) == tid)
                            .unwrap_or(false)
                });
            (active, if active { "自动启用" } else { "自动待机" })
        }
    }
}

/// 将手势 Profile 内部名称转为易读中文显示名
fn gesture_profile_display_name(name: &str) -> String {
    match name {
        "default" => "全局默认".to_string(),
        "browser" => "浏览器通用".to_string(),
        "special_desktop" => "Windows 桌面".to_string(),
        "special_taskbar" => "Windows 任务栏".to_string(),
        other => {
            if let Some(app) = other.strip_prefix("app_") {
                format!("专属: {app}")
            } else {
                other.to_string()
            }
        }
    }
}

/// 提取手势嵌套 `action` 对象的可读摘要：(动作名, 类型微标签, 执行详情)
fn format_gesture_action_summary(action: &Value) -> (String, &'static str, String) {
    let atype = action.get("type").and_then(Value::as_i64).unwrap_or(0);
    let raw_name = action
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let (badge, detail) = match atype {
        0 => {
            let ks = action.get("keyStroke").and_then(Value::as_str).unwrap_or("").trim();
            ("快捷键", if ks.is_empty() { "未配置按键".to_string() } else { ks.to_string() })
        }
        1 => {
            let script = action.get("luaScript").and_then(Value::as_str).unwrap_or("");
            let first_line = script
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("Lua 自定义脚本");
            let truncated: String = first_line.chars().take(48).collect();
            ("Lua 脚本", truncated)
        }
        2 => {
            let cmd_idx = action.get("builtinCmd").and_then(Value::as_i64).unwrap_or(0);
            let lbl = builtin_command_label(cmd_idx);
            let param = action.get("builtinParam").and_then(Value::as_str).unwrap_or("").trim();
            let det = if param.is_empty() {
                format!("#{cmd_idx} {lbl}")
            } else {
                format!("#{cmd_idx} {lbl} ({param})")
            };
            ("内置命令", det)
        }
        3 => {
            let path = action.get("programPath").and_then(Value::as_str).unwrap_or("").trim();
            let args = action.get("programArgs").and_then(Value::as_str).unwrap_or("").trim();
            let det = if args.is_empty() {
                path.to_string()
            } else {
                format!("{path} {args}")
            };
            ("运行程序", if det.is_empty() { "未配置路径".to_string() } else { det })
        }
        4 => {
            let sh = action.get("shellType").and_then(Value::as_str).unwrap_or("powershell");
            let cmd = action.get("shellCommand").and_then(Value::as_str).unwrap_or("").trim();
            let truncated: String = cmd.chars().take(48).collect();
            ("Shell 命令", if truncated.is_empty() { format!("[{sh}] 未配置命令") } else { format!("[{sh}] {truncated}") })
        }
        _ => ("动作", String::new()),
    };

    let name = if !raw_name.is_empty() {
        raw_name.to_string()
    } else if !detail.is_empty() {
        detail.clone()
    } else {
        badge.to_string()
    };
    (name, badge, detail)
}

/// 手势编辑器：向手势编码追加方向段或替换为滚轮/单击
fn append_gesture_direction(current: &str, token: &str) -> String {
    let trimmed = current.trim();
    let (prefix, bare) = match trimmed.rfind('+') {
        Some(pos) => (&trimmed[..=pos], trimmed[pos + 1..].trim()),
        None => ("", trimmed),
    };
    if matches!(token, "WheelUp" | "WheelDown" | "Click") {
        return format!("{prefix}{token}");
    }
    let bare_up = bare.to_ascii_uppercase();
    if bare.is_empty() || matches!(bare_up.as_str(), "WHEELUP" | "WHEELDOWN" | "CLICK") {
        return format!("{prefix}{token}");
    }
    let seg_count = bare.split('-').filter(|s| !s.is_empty()).count();
    if seg_count >= 6 {
        return trimmed.to_string();
    }
    format!("{prefix}{bare}-{token}")
}

/// 手势编辑器：切换/设置前缀（边缘 / 按键 / 修饰键）并保持现有裸轨迹
fn set_gesture_code_prefix(
    current: &str,
    next_edge: Option<Option<&'static str>>,
    next_btn: Option<&'static str>,
    toggle_mod: Option<&'static str>,
) -> String {
    let (mut edge, mut btn, mut mods, bare_up) = parse_gesture_code_parts(current);
    if let Some(e) = next_edge {
        edge = e;
    }
    if let Some(b) = next_btn {
        btn = b;
    }
    if let Some(m) = toggle_mod {
        if let Some(pos) = mods.iter().position(|x| *x == m) {
            mods.remove(pos);
        } else {
            mods.push(m);
        }
    }
    let mut out = String::new();
    if let Some(e) = edge {
        out.push_str(match e {
            "top" => "TopEdge+",
            "bottom" => "BottomEdge+",
            "left" => "LeftEdge+",
            "right" => "RightEdge+",
            _ => "",
        });
    }
    for m in ["Ctrl", "Alt", "Shift"] {
        if mods.contains(&m) {
            out.push_str(m);
            out.push('+');
        }
    }
    match btn {
        "middle" => out.push_str("Middle+"),
        "x1" => out.push_str("X1+"),
        "x2" => out.push_str("X2+"),
        "left" => out.push_str("Left+"),
        _ => {}
    }
    let bare_pretty = match bare_up.as_str() {
        "WHEELUP" => "WheelUp".to_string(),
        "WHEELDOWN" => "WheelDown".to_string(),
        "CLICK" => "Click".to_string(),
        other => other.to_string(),
    };
    out.push_str(&bare_pretty);
    out
}

/// 键盘映射目标类型中文徽章文案
fn remap_target_type_label(t: &str) -> &'static str {
    match t {
        "key" => "单键",
        "combo" => "组合键",
        "builtin" | "command" => "内置命令",
        "program" => "启动程序",
        "text" => "输入文本",
        "disabled" => "屏蔽按键",
        _ => "单键",
    }
}

/// 键盘映射目标值可读展示文本
fn format_remap_target_summary(rule: &Value) -> String {
    let ttype = rule.get("targetType").and_then(Value::as_str).unwrap_or("key");
    let tval = rule
        .get("targetValue")
        .map(|v| {
            v.as_str()
                .map(String::from)
                .or_else(|| v.as_i64().map(|n| n.to_string()))
                .unwrap_or_default()
        })
        .unwrap_or_default();
    match ttype {
        "disabled" => "已屏蔽（吞没按键）".to_string(),
        "builtin" | "command" => {
            if let Ok(idx) = tval.trim().parse::<i64>() {
                let lbl = builtin_command_label(idx);
                let param = rule
                    .get("commandParam")
                    .or_else(|| rule.get("builtinParam"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if param.is_empty() {
                    format!("#{idx} {lbl}")
                } else {
                    format!("#{idx} {lbl} ({param})")
                }
            } else {
                tval
            }
        }
        "program" => {
            let p = rule
                .pointer("/program/path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(tval.as_str());
            let args = rule
                .pointer("/program/args")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if args.is_empty() {
                p.to_string()
            } else {
                format!("{p} {args}")
            }
        }
        "text" => {
            let short: String = tval.chars().take(42).collect();
            format!("\"{short}\"")
        }
        _ => tval,
    }
}

/// 紧凑单行微标签胶囊（严格遵循字号 >= 11.8px 与 Medium 字重底线）
fn micro_tag(text: impl Into<String>, accent: bool, pal: GpuiPalette) -> Div {
    div()
        .px(px(6.5))
        .py(px(1.5))
        .rounded(px(R_CHIP))
        .bg(if accent { pal.accent_soft } else { pal.control_track })
        .border_1()
        .border_color(if accent { pal.accent_border } else { pal.border_hairline })
        .text_size(px(11.8))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if accent { pal.accent_text } else { pal.text_secondary })
        .child(text.into())
}

/// Picasa 看图器 41 种图像格式分类矩阵
const PICASA_FORMAT_GROUPS: &[(&str, &[&str])] = &[
    ("常规位图 (12)", &["JPG", "JPEG", "JPE", "PNG", "BMP", "GIF", "ICO", "CUR", "TIF", "TIFF", "TGA", "BMP2"]),
    ("现代高压缩与动图 (8)", &["WEBP", "AVIF", "HEIC", "HEIF", "JXL", "JP2", "APNG", "PSD"]),
    ("专业相机 RAW (15)", &["CR2", "CR3", "NEF", "ARW", "DNG", "ORF", "RW2", "PEF", "RAF", "SRW", "SRF", "SR2", "KDC", "DCR", "MRW"]),
    ("HDR 与矢量辅助 (6)", &["HDR", "EXR", "SVG", "DDS", "QOI", "PPM"]),
];

impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 待办清单工作台 (todo) — 直连 TodoStore WAL + 快速录入 + Microsoft To Do 双通道导入
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_todo_page(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (my_day, important, planned, completed) = self.todo_counts;

        v_flex()
            .gap(px(14.0))
            // 极净横幅 + 独立窗口唯一主色入口
            .child(
                gradient_hero_card(pal).child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(12.0))
                        .child(
                            v_flex()
                                .gap(px(2.5))
                                .child(div().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).child("Tools3000 原生待办清单 (To Do)"))
                                .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("纯 Rust WAL 原子持久存储，支持独立固定到 Windows 任务栏与多清单管理")),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .child(
                                    std_button("todo-refresh-local", "刷新统计", BTN_H_STANDARD)
                                        .outline()
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_todo_local_state();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button("todo-open-standalone", "打开独立待办窗口", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("external-link"))
                                        .on_click(|_, _, _| {
                                            push_host_command(HostUiCommand::ShowTodo { view: None });
                                        }),
                                ),
                        ),
                ),
            )
            // 4 枚扁平实时统计 KPI 卡（点击直达对应视图）
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .children([
                        ("我的一天", my_day, LIST_MY_DAY, "sun", true),
                        ("重要任务", important, LIST_IMPORTANT, "star", false),
                        ("已计划日程", planned, LIST_PLANNED, "calendar", false),
                        ("已完成归档", completed, LIST_COMPLETED, "square-check", false),
                    ].into_iter().map(|(lbl, count, view_id, ic, accent)| {
                        let target_view = view_id.to_string();
                        v_flex()
                            .id(SharedString::from(format!("todo-stat-{view_id}")))
                            .flex_1()
                            .p(px(13.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
                            .cursor_pointer()
                            .gap(px(6.0))
                            .on_click(move |_, _, _| {
                                push_host_command(HostUiCommand::ShowTodo {
                                    view: Some(target_view.clone()),
                                });
                            })
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(lucide_svg(ic, 14.5).text_color(if accent { pal.accent_text } else { pal.text_muted }))
                                    .child(lucide_svg("arrow-up-right", 13.0).text_color(pal.text_muted)),
                            )
                            .child(div().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(if accent { pal.accent_text } else { pal.text_primary }).child(count.to_string()))
                            .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child(lbl))
                    })),
            )
            // 内嵌快速录入条（回车直接写入 TodoStore 并刷新统计）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("快速录入待办至「我的一天」"))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(div().flex_1().child(Input::new(&self.todo_quick_add_input).cleanable(true)))
                            .child(
                                std_button("todo-quick-add-btn", "添加", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let raw = this.todo_quick_add_input.read(cx).value().trim().to_string();
                                        if raw.is_empty() {
                                            this.toast_text = Some(("请输入待办事项标题后再点击添加".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        this.quick_add_todo_task(&raw, cx);
                                        this.todo_quick_add_input.update(cx, |s, cx| s.set_value("", window, cx));
                                    })),
                            ),
                    ),
            )
            // 从 Microsoft To Do 双通道无损导入快捷入口卡（扁平列表无套盒）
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
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("从 Microsoft To Do 一键无损导入"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("支持直接读取本机客户端 SQLite 数据库，或导入 JSON / Outlook CSV / Markdown 文件（全自动幂等去重）")),
                            )
                            .child(
                                std_button(
                                    "todo-browse-import",
                                    if self.todo_importing { "正在选择文件..." } else { "选择文件导入" },
                                    BTN_H_STANDARD,
                                )
                                .outline()
                                .disabled(self.todo_importing)
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.browse_and_import_todo_file(cx);
                                })),
                            ),
                    )
                    .child(if self.todo_detected_ms_dbs.is_empty() {
                        div()
                            .text_size(px(12.0))
                            .text_color(pal.text_muted)
                            .child("未在当前系统检测到本地 Microsoft To Do 客户端数据库，您仍可通过右上角按钮手动选择导出的 JSON / CSV / Markdown / SQLite 文件完成迁移。")
                            .into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .child(
                                div()
                                    .py(px(7.0))
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(format!("已自动探测到 {} 个本机 Microsoft To Do 客户端数据库", self.todo_detected_ms_dbs.len())),
                            )
                            .children(self.todo_detected_ms_dbs.iter().enumerate().map(|(idx, db)| {
                                h_flex()
                                    .px(px(6.0))
                                    .py(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap(px(1.5))
                                            .child(div().text_size(px(12.8)).font_weight(FontWeight::MEDIUM).truncate().child(db.account_hint.clone()))
                                            .child(div().text_size(px(11.8)).text_color(pal.text_muted).truncate().child(format!(
                                                "{} · {}",
                                                format_bytes_human(db.size_bytes),
                                                db.path.display()
                                            ))),
                                    )
                                    .child(
                                        std_button(SharedString::from(format!("todo-imp-ms-{idx}")), "一键导入", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("download"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.import_ms_todo_local_db(idx, cx);
                                            })),
                                    )
                            }))
                            .into_any_element()
                    })
                    .when_some(self.todo_last_import_summary.clone(), |col, msg| {
                        col.child(
                            h_flex()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(7.0))
                                .items_center()
                                .child(lucide_svg("square-check", 14.0).text_color(pal.accent_text))
                                .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).text_color(pal.text_primary).child(msg)),
                        )
                    }),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 截图与录屏工作台 (capture) — 贴图 32 组分组管理器 + 固定选区 + 录屏硬件探测
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_capture_workbench(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "pin_region" => self.render_capture_pin_region_workbench(pal, is_narrow, cx).into_any_element(),
            "recording" => self.render_capture_recording_caps_card(pal, is_narrow, cx).into_any_element(),
            _ => div().into_any_element(),
        }
    }

    fn render_capture_pin_region_workbench(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let total_pins = self.pin_group_state.get("totalCount").and_then(Value::as_i64).unwrap_or(0);
        let ungrouped = self.pin_group_state.get("ungroupedCount").and_then(Value::as_i64).unwrap_or(0);
        let all_hidden = self.pin_group_state.get("allHidden").and_then(Value::as_bool).unwrap_or(false);
        let groups = self
            .pin_group_state
            .get("catalog")
            .or_else(|| self.pin_group_state.get("groups"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        v_flex()
            .gap(px(14.0))
            // 贴图 32 组分组管理器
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
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("贴图 32 组实时分组管理器"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(format!("当前屏幕贴图：{total_pins} 张（未分组 {ungrouped} 张），支持新建、智能整理、改名与整组解散"))),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("pin-grp-new", "新建分组", BTN_H_COMPACT)
                                            .primary()
                                            .icon(t3k_btn_icon("plus"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "capture.pinGroupControl",
                                                    json!({ "createNewGroup": true }),
                                                    "已创建并激活新的贴图分组",
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("pin-grp-arrange", "整理全部贴图", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("layout-grid"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "capture.pinGroupControl",
                                                    json!({ "arrangeAll": true }),
                                                    "已按网格整齐排列全部贴图",
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("pin-grp-hide", if all_hidden { "恢复全部显示" } else { "隐藏全部贴图" }, BTN_H_COMPACT)
                                            .outline()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "capture.pinGroupControl",
                                                    json!({ "toggleHideAll": true }),
                                                    "已切换全部贴图显隐状态",
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .when_some(self.editing_pin_group_id, |col, gid| {
                        col.child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).child(format!("重命名分组 #{gid}：")))
                                .child(div().flex_1().child(Input::new(&self.pin_group_name_input).cleanable(true)))
                                .child(
                                    std_button("pin-grp-save-name", "保存名称", BTN_H_STANDARD)
                                        .outline()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let name = this.pin_group_name_input.read(cx).value().trim().to_string();
                                            this.editing_pin_group_id = None;
                                            this.pin_group_name_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.invoke_host_action_and_refresh(
                                                "capture.pinGroupControl",
                                                json!({ "renameGroup": { "id": gid, "name": name } }),
                                                format!("已更新贴图分组 #{gid} 名称"),
                                                "capture",
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    std_button("pin-grp-cancel-name", "取消", BTN_H_STANDARD)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.editing_pin_group_id = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .child(if groups.is_empty() {
                        div().text_size(px(12.0)).text_color(pal.text_muted).child("暂无活跃贴图分组；按 F3 贴图或点击「新建分组」即可编组管理").into_any_element()
                    } else {
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .children(groups.into_iter().take(16).map(|g| {
                                let gid = g.get("id").and_then(Value::as_i64).unwrap_or(1);
                                let cnt = g.get("count").and_then(Value::as_i64).unwrap_or(0);
                                let label = g
                                    .get("fullLabel")
                                    .or_else(|| g.get("shortLabel"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("分组")
                                    .to_string();
                                let col_hex = g
                                    .get("colorHex")
                                    .and_then(Value::as_str)
                                    .and_then(parse_hex_color)
                                    .unwrap_or(pal.accent_hex);

                                h_flex()
                                    .h(px(30.0))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(div().size(px(8.0)).rounded(px(99.0)).bg(rgb(col_hex)))
                                    .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).child(format!("{label} ({cnt})")))
                                    .child(
                                        icon_button(SharedString::from(format!("pg-ren-{gid}")), "pencil", "重命名此分组", 24.0)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.editing_pin_group_id = Some(gid);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        icon_button(SharedString::from(format!("pg-dis-{gid}")), "x", "解散此分组", 24.0)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "capture.pinGroupControl",
                                                    json!({ "dissolveGroup": gid }),
                                                    format!("已解散贴图分组 #{gid}"),
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            // 固定选区与历史选区扁平列表管理（零盒中套盒）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("固定选区与历史选区 ({})", self.saved_regions.len())))
                            .child(
                                std_button("reg-clear-unpinned", "清空未置顶", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "capture.clearRegionHistory",
                                            json!({}),
                                            "已清理未置顶的历史截图选区",
                                            "capture",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(if self.saved_regions.is_empty() {
                        div().text_size(px(12.0)).text_color(pal.text_muted).child("暂无已记忆选区；完成区域截图后将自动记录，截图时按 R 键可一键轮换复用").into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(self.saved_regions.iter().enumerate().take(12).map(|(idx, reg)| {
                                let rid = reg.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                let name = reg.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("历史选区").to_string();
                                let pinned = reg.get("pinned").and_then(Value::as_bool).unwrap_or(false);
                                let w = match (reg.get("l").and_then(Value::as_i64), reg.get("r").and_then(Value::as_i64)) {
                                    (Some(l), Some(r)) => (r - l).max(0),
                                    _ => reg.get("width").and_then(Value::as_i64).unwrap_or(0),
                                };
                                let h = match (reg.get("t").and_then(Value::as_i64), reg.get("b").and_then(Value::as_i64)) {
                                    (Some(t), Some(b)) => (b - t).max(0),
                                    _ => reg.get("height").and_then(Value::as_i64).unwrap_or(0),
                                };
                                let rid_pin = rid.clone();
                                let rid_run = rid.clone();
                                let rid_del = rid.clone();
                                h_flex()
                                    .min_h(px(36.0))
                                    .px(px(6.0))
                                    .py(px(5.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(lucide_svg(if pinned { "pin" } else { "history" }, 14.0).text_color(if pinned { pal.accent_text } else { pal.text_muted }))
                                            .child(div().text_size(px(12.8)).font_weight(FontWeight::MEDIUM).child(name))
                                            .child(div().text_size(px(11.8)).text_color(pal.text_muted).child(format!("{w} x {h} px"))),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .when(!is_narrow, |r| {
                                                r.child(
                                                    std_button(SharedString::from(format!("reg-run-{idx}")), "复截", BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.invoke_host_action(
                                                                "capture.triggerWithRegion",
                                                                json!({ "id": rid_run }),
                                                                "已按该选区拉起截图".into(),
                                                                cx,
                                                            );
                                                        })),
                                                )
                                            })
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("reg-pin-{idx}")),
                                                    if pinned { "取消置顶" } else { "置顶" },
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.setRegionPinned",
                                                        json!({ "id": rid_pin, "pinned": !pinned }),
                                                        if !pinned { "已将该选区置顶固定" } else { "已取消选区置顶" },
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                flat_trash_button(
                                                    SharedString::from(format!("reg-del-{idx}")),
                                                    "删除选区",
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.deleteRegion",
                                                        json!({ "id": rid_del }),
                                                        "已删除该历史选区",
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }

    fn render_capture_recording_caps_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let backends = self
            .rec_capabilities
            .get("captureBackends")
            .and_then(Value::as_array);
        let (backend_val, backend_sub) = if let Some(arr) = backends.filter(|a| !a.is_empty()) {
            let avail: Vec<&Value> = arr
                .iter()
                .filter(|b| b.get("available").and_then(Value::as_bool).unwrap_or(false))
                .collect();
            let best = avail
                .iter()
                .find(|b| b.get("accelerated").and_then(Value::as_bool).unwrap_or(false))
                .or_else(|| avail.first())
                .and_then(|b| b.get("name").or_else(|| b.get("id")).and_then(Value::as_str))
                .unwrap_or("WGC / DXGI");
            let accel = avail
                .iter()
                .any(|b| b.get("accelerated").and_then(Value::as_bool).unwrap_or(false));
            (
                format!("{best} ({} 可用)", avail.len()),
                Some(if accel {
                    format!("共探测 {} 个采集通道 · 支持 GPU 加速", arr.len())
                } else {
                    format!("共探测 {} 个采集通道", arr.len())
                }),
            )
        } else {
            ("自动探测 (WGC / DXGI)".to_string(), Some("联机后自动识别本机采集后端".to_string()))
        };

        let encoders = self.rec_capabilities.get("encoders").and_then(Value::as_array);
        let (enc_val, enc_sub) = if let Some(arr) = encoders.filter(|a| !a.is_empty()) {
            let hw_list: Vec<&str> = arr
                .iter()
                .filter(|e| e.get("hardware").and_then(Value::as_bool).unwrap_or(false))
                .filter_map(|e| e.get("name").or_else(|| e.get("format")).and_then(Value::as_str))
                .collect();
            if !hw_list.is_empty() {
                let first = hw_list[0];
                (
                    format!("{first} ({} 个硬件)", hw_list.len()),
                    Some(format!("共 {} 个可用视频编码器", arr.len())),
                )
            } else {
                let first = arr[0]
                    .get("name")
                    .or_else(|| arr[0].get("format"))
                    .and_then(Value::as_str)
                    .unwrap_or("软件编码");
                (
                    format!("{first} ({} 个可用)", arr.len()),
                    Some("当前环境使用 CPU 编码回退".to_string()),
                )
            }
        } else {
            ("自动探测 (Media Foundation)".to_string(), Some("支持 H.264 / H.265 / WebM / GIF".to_string()))
        };

        let audio_devs = self.rec_capabilities.get("audioDevices").and_then(Value::as_array);
        let (aud_val, aud_sub) = if let Some(arr) = audio_devs {
            let sys_cnt = arr
                .iter()
                .filter(|d| d.get("systemAudio").and_then(Value::as_bool).unwrap_or(false))
                .count();
            let mic_cnt = arr.len().saturating_sub(sys_cnt);
            (
                format!("共 {} 台设备", arr.len()),
                Some(format!(
                    "系统内录 {} · 麦克风 {} 台",
                    if sys_cnt > 0 { "已就绪" } else { "未检测到" },
                    mic_cnt
                )),
            )
        } else {
            ("0 台设备".to_string(), Some("点击右上角重新探测音频设备".to_string()))
        };

        v_flex()
            .gap(px(10.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(section_heading("录屏硬件能力与采集设备状态", pal))
                    .child(
                        std_button("rec-refresh-caps", "重新探测硬件", BTN_H_COMPACT)
                            .outline()
                            .icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fetch_rpc_into("_rec_caps", "recording.getCapabilities", json!({}), cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(metric_tile("画面采集后端", backend_val, backend_sub, true, pal))
                    .child(metric_tile("硬件视频编码器", enc_val, enc_sub, false, pal))
                    .child(metric_tile("音频采集设备", aud_val, aud_sub, false, pal)),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 截图历史工作台 (history)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_history_page(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let q = self.history_filter.trim().to_ascii_lowercase();
        let filtered: Vec<&Value> = self
            .history_items
            .iter()
            .filter(|it| {
                if q.is_empty() {
                    return true;
                }
                let path = it.get("filePath").or_else(|| it.get("path")).and_then(Value::as_str).unwrap_or("");
                let ts = it.get("timestamp").or_else(|| it.get("createdAt")).and_then(Value::as_str).unwrap_or("");
                path.to_ascii_lowercase().contains(&q) || ts.to_ascii_lowercase().contains(&q)
            })
            .collect();

        v_flex()
            .gap(px(16.0))
            .child(
                h_flex()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(div().flex_1().min_w(px(220.0)).child(Input::new(&self.history_search_input).cleanable(true)))
                    .child(
                        std_button("hist-refresh", "刷新历史", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fetch_domain_for_page("history", cx);
                            })),
                    )
                    .child(
                        std_button("hist-clear", "清空历史", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("trash-2"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action_and_refresh(
                                    "history.clear",
                                    json!({}),
                                    "已清空截图历史记录",
                                    "history",
                                    cx,
                                );
                            })),
                    ),
            )
            .child(if filtered.is_empty() {
                elevated_card(pal)
                    .p(px(28.0))
                    .items_center()
                    .gap(px(8.0))
                    .child(lucide_svg("history", 22.0).text_color(pal.text_muted))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("暂无截图历史记录"))
                    .child(div().text_size(px(12.2)).text_color(pal.text_muted).child("按下 F1 完成区域截图后，将自动出现在此处，支持一键贴图、复制与另存"))
                    .child(
                        std_button("hist-try-cap", "立即截图一次", BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("camera"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action("capture.triggerScreenshot", json!({}), "已拉起区域截图".into(), cx);
                            })),
                    )
                    .into_any_element()
            } else {
                elevated_card(pal)
                    .overflow_hidden()
                    .children(filtered.into_iter().enumerate().map(|(idx, item)| {
                        let id = item.get("id").and_then(Value::as_u64).unwrap_or(0);
                        let orig_idx = item.get("index").and_then(Value::as_i64).unwrap_or(idx as i64);
                        let w = item.get("width").and_then(Value::as_i64).unwrap_or(0);
                        let h = item.get("height").and_then(Value::as_i64).unwrap_or(0);
                        let ts = item.get("timestamp").or_else(|| item.get("createdAt")).and_then(Value::as_str).unwrap_or("近期截图").to_string();
                        let fpath = item.get("filePath").or_else(|| item.get("path")).and_then(Value::as_str).unwrap_or("内存暂存截图").to_string();
                        let payload_id = if id > 0 { json!({ "id": id }) } else { json!({ "index": orig_idx }) };
                        let p_pin = payload_id.clone();
                        let p_copy = payload_id.clone();
                        let p_save = payload_id.clone();
                        let p_del = payload_id.clone();
                        let fpath_pin = fpath.clone();

                        div()
                            .w_full()
                            .px(px(16.0))
                            .py(px(11.0))
                            .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                            .hover(move |s| s.bg(pal.wash))
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row().items_center().justify_between())
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(lucide_svg("image", 15.0).text_color(pal.text_muted))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                h_flex()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(format!("截图 #{}", idx + 1)))
                                                    .child(div().text_size(px(11.8)).text_color(pal.accent_text).child(format!("{w} x {h} px")))
                                                    .child(div().text_size(px(11.8)).text_color(pal.text_muted).child(ts)),
                                            )
                                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).truncate().child(fpath)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        std_button(SharedString::from(format!("h-pin-{idx}")), "贴图", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("pin"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if fpath_pin != "内存暂存截图" && !fpath_pin.is_empty() {
                                                    this.invoke_host_action(
                                                        "capture.pinImageFile",
                                                        json!({ "path": fpath_pin }),
                                                        "已将历史截图贴到屏幕".into(),
                                                        cx,
                                                    );
                                                } else {
                                                    this.invoke_host_action(
                                                        "history.open",
                                                        p_pin.clone(),
                                                        "已在屏幕上重新打开历史截图".into(),
                                                        cx,
                                                    );
                                                }
                                            })),
                                    )
                                    .child(
                                        std_button(SharedString::from(format!("h-cp-{idx}")), "复制", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("copy"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "capture.copyHistoryItem",
                                                    p_copy.clone(),
                                                    "已将历史截图复制到剪贴板".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button(SharedString::from(format!("h-sv-{idx}")), "另存", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("download"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "capture.saveHistoryItemAs",
                                                    p_save.clone(),
                                                    "已打开另存为对话框".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        flat_trash_button(
                                            SharedString::from(format!("h-del-{idx}")),
                                            "删除此条记录",
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "history.remove",
                                                p_del.clone(),
                                                "已删除该条截图历史",
                                                "history",
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                    }))
                    .into_any_element()
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 文本识别与翻译工作台 (ocr) — 三通道中性分段 + 3 离线 AI 模型单卡扁平清单
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_ocr_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "translate" => {
                let provider = self
                    .domains
                    .get("translate")
                    .and_then(|v| v.get("provider"))
                    .and_then(Value::as_str)
                    .unwrap_or("free")
                    .to_string();
                let providers: &[(&str, &str)] = &[
                    ("free", "免费多通道（Edge / Google）"),
                    ("openai", "OpenAI 兼容 API"),
                    ("deepl", "DeepL 专业 API"),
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
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("三通道翻译引擎路由与连通性测试"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("免费免配置开箱即用，也可无缝切换至自建 OpenAI 兼容或 DeepL 接口")),
                            )
                            .child(
                                std_button("tr-test-conn", "测试翻译连接", BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("zap"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "translate.testConnection",
                                            json!({}),
                                            "翻译引擎连通性测试通过，响应正常".into(),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        segmented_track(pal)
                            .w_full()
                            .children(providers.iter().map(|(pid, lbl)| {
                                let active = provider.eq_ignore_ascii_case(pid);
                                let next_p = (*pid).to_string();
                                segmented_item(
                                    SharedString::from(format!("tr-prov-{pid}")),
                                    *lbl,
                                    active,
                                    26.0,
                                    pal,
                                )
                                .flex_1()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let dom = this.domains.entry("translate".to_string()).or_insert_with(|| json!({}));
                                    write_dotted_value(dom, "provider", json!(next_p));
                                    this.invoke_host_action_and_refresh(
                                        "translate.updateSettings",
                                        json!({ "provider": next_p }),
                                        format!("已切换翻译通道为：{lbl}"),
                                        "ocr",
                                        cx,
                                    );
                                }))
                            })),
                    )
                    .into_any_element()
            }
            "models" => {
                let ms = self.ocr_status.get("modelStatus").unwrap_or(&self.ocr_status);
                let mobile_ok = ms.get("installed").and_then(Value::as_bool).unwrap_or(false);
                let server_ok = ms.get("serverInstalled").and_then(Value::as_bool).unwrap_or(false);
                let dl_mobile = ms.get("downloading").and_then(Value::as_bool).unwrap_or(false);
                let dl_server = ms.get("downloadingServer").and_then(Value::as_bool).unwrap_or(false);
                let dl_pct = ms.get("progressPercent").and_then(Value::as_i64).unwrap_or(0);
                let inpaint_ok = self.inpaint_status.get("installed").and_then(Value::as_bool).unwrap_or(false);
                let dl_inpaint = self.inpaint_status.get("downloading").and_then(Value::as_bool).unwrap_or(false);

                v_flex()
                    .gap(px(8.0))
                    .child(section_heading("离线 AI 模型仓库（全本地推理，零数据上传）", pal))
                    .child(
                        elevated_card(pal)
                            .overflow_hidden()
                            .child(self.render_ai_model_row(
                                "model-mobile",
                                "DeepOCR PP-OCRv6 轻量极速模型 (Mobile)",
                                "体积约 16 MB · 毫秒级中英混排、代码与屏幕小字高精度识别",
                                mobile_ok,
                                dl_mobile,
                                dl_pct,
                                "ocr.downloadModel",
                                json!({ "tier": "mobile" }),
                                "ocr.cancelModelDownload",
                                None,
                                true,
                                pal,
                                cx,
                            ))
                            .child(self.render_ai_model_row(
                                "model-server",
                                "DeepOCR Server 服务端高精度模型",
                                "体积约 85 MB · 复杂排版、密集表格与低清晰度文档识别率更高",
                                server_ok,
                                dl_server,
                                dl_pct,
                                "ocr.downloadModel",
                                json!({ "tier": "server" }),
                                "ocr.cancelModelDownload",
                                Some("ocr.deleteServerModel"),
                                false,
                                pal,
                                cx,
                            ))
                            .child(self.render_ai_model_row(
                                "model-inpaint",
                                "AI 橡皮擦局部修补模型 (LaMa Inpaint)",
                                "截图与贴图标注中一键无痕抹除敏感文字、水印与杂物",
                                inpaint_ok,
                                dl_inpaint,
                                self.inpaint_status.get("progressPercent").and_then(Value::as_i64).unwrap_or(0),
                                "capture.downloadInpaintModel",
                                json!({}),
                                "capture.cancelInpaintModelDownload",
                                Some("capture.deleteInpaintModel"),
                                false,
                                pal,
                                cx,
                            )),
                    )
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_ai_model_row(
        &self,
        id: &'static str,
        title: &'static str,
        desc: &'static str,
        installed: bool,
        downloading: bool,
        progress_pct: i64,
        dl_rpc: &'static str,
        dl_payload: Value,
        cancel_rpc: &'static str,
        delete_rpc: Option<&'static str>,
        is_first: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .w_full()
            .px(px(16.0))
            .py(px(12.0))
            .when(!is_first, |r| r.border_t_1().border_color(pal.divider))
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(10.0))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(220.0))
                    .gap(px(2.5))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().text_size(px(13.2)).font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(if downloading {
                                pulsing_status_pill(SharedString::from(format!("dl-{id}")), pal.accent, format!("下载中 {progress_pct}%"), pal)
                            } else if installed {
                                status_pill(pal.success, "已就绪", pal)
                            } else {
                                status_pill(pal.text_muted, "未下载", pal)
                            }),
                    )
                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(desc)),
            )
            .child(
                h_flex()
                    .gap(px(6.0))
                    .when(downloading, |r| {
                        r.child(
                            std_button(SharedString::from(format!("cancel-{id}")), "取消下载", BTN_H_COMPACT)
                                .outline()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action_and_refresh(
                                        cancel_rpc,
                                        json!({}),
                                        "已取消模型下载",
                                        "ocr",
                                        cx,
                                    );
                                })),
                        )
                    })
                    .when(!downloading && !installed, |r| {
                        r.child(
                            std_button(SharedString::from(format!("dl-btn-{id}")), "下载模型", BTN_H_COMPACT)
                                .outline()
                                .icon(t3k_btn_icon("download"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action_and_refresh(
                                        dl_rpc,
                                        dl_payload.clone(),
                                        format!("已启动「{title}」后台下载"),
                                        "ocr",
                                        cx,
                                    );
                                })),
                        )
                    })
                    .when(installed && delete_rpc.is_some(), |r| {
                        let del_m = delete_rpc.unwrap();
                        r.child(
                            std_button(SharedString::from(format!("del-btn-{id}")), "卸载", BTN_H_COMPACT)
                                .outline()
                                .icon(t3k_btn_icon("trash-2"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action_and_refresh(
                                        del_m,
                                        json!({}),
                                        format!("已卸载离线模型：{title}"),
                                        "ocr",
                                        cx,
                                    );
                                })),
                        )
                    }),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 5. 历史剪贴板工作台 (clipboard)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_clipboard_workbench(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let total = self.clipboard_stats.get("totalCount").or_else(|| self.clipboard_stats.get("total")).and_then(Value::as_u64).unwrap_or(0);
        let pinned = self.clipboard_stats.get("pinnedCount").or_else(|| self.clipboard_stats.get("pinned")).and_then(Value::as_u64).unwrap_or(0);
        let images = self.clipboard_stats.get("imageCount").or_else(|| self.clipboard_stats.get("images")).and_then(Value::as_u64).unwrap_or(0);
        let db_bytes = self
            .clipboard_stats
            .get("diskBytes")
            .or_else(|| self.clipboard_stats.get("contentBytes"))
            .or_else(|| self.clipboard_stats.get("dbSizeBytes"))
            .or_else(|| self.clipboard_stats.get("storageBytes"))
            .and_then(Value::as_u64)
            .unwrap_or(0);

        v_flex()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(metric_tile("已存历史条目", format!("{total} 条"), None, true, pal))
                    .child(metric_tile("已置顶条目", format!("{pinned} 条"), None, false, pal))
                    .child(metric_tile("已捕获图片", format!("{images} 张"), None, false, pal))
                    .child(metric_tile("本地数据库体积", format_bytes_human(db_bytes), None, false, pal)),
            )
            .child(
                h_flex()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(
                        std_button("clip-open-now", "立即呼出历史剪贴板", BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("clipboard-list"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "clipboard.showWindow",
                                    json!({}),
                                    "已呼出历史剪贴板窗口".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("clip-cap-pos", "捕获当前固定位置", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("pin"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "clipboard.captureFixedPlacement",
                                    json!({}),
                                    "已将当前剪贴板窗口位置记录为固定锚点".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("clip-rst-pos", "重置弹出位置", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "clipboard.resetPlacement",
                                    json!({}),
                                    "已重置剪贴板多屏位置锚点".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("clip-open-dir", "打开数据目录", BTN_H_STANDARD)
                            .ghost()
                            .icon(t3k_btn_icon("folder-open"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "clipboard.openDataDir",
                                    json!({}),
                                    "已打开剪贴板数据库存储目录".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("clip-clear-hist", "清空非置顶历史", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("trash-2"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action_and_refresh(
                                    "clipboard.clearHistory",
                                    json!({ "keepPinned": true }),
                                    "已清空所有未置顶的剪贴板历史记录",
                                    "clipboard",
                                    cx,
                                );
                            })),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 6. 鼠标手势工作台 (gesture) — 全量 Profile/映射 CRUD + 17 真实触发器 + 作用域 + 专业软件避让
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_gesture_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if self.active_sub_tab != "rules" && !self.active_sub_tab.is_empty() {
            return div().into_any_element();
        }

        // 惰性初始化本工作台动态输入框（零新增结构体字段依赖）
        let gst_search_inp = self.get_or_create_input(
            "gst-search-query",
            "按轨迹方向、动作名称、快捷键或备注筛选手势...",
            window,
            cx,
        );
        let gst_code_inp = self.get_or_create_input(
            "gst-edit-code",
            "手势编码（如 D-R / Middle+L / LeftEdge+WheelUp）",
            window,
            cx,
        );
        let gst_name_inp = self.get_or_create_input(
            "gst-edit-name",
            "动作显示名称（如 关闭标签页 / 区域截图）",
            window,
            cx,
        );
        let gst_desc_inp = self.get_or_create_input(
            "gst-edit-desc",
            "动作说明备注（可选）",
            window,
            cx,
        );
        let gst_ks_inp = self.get_or_create_input(
            "gst-edit-keystroke",
            "组合键（如 Alt+Left / Ctrl+W / Win+Tab）",
            window,
            cx,
        );
        let gst_bcmd_inp = self.get_or_create_input(
            "gst-edit-builtin-cmd",
            "内置命令编号（0-56，或点击下方快捷选项）",
            window,
            cx,
        );
        let gst_bparam_inp = self.get_or_create_input(
            "gst-edit-builtin-param",
            "可选命令参数（如分屏布局 ID / 工作区 ID）",
            window,
            cx,
        );
        let gst_ppath_inp = self.get_or_create_input(
            "gst-edit-prog-path",
            "程序路径或命令（如 notepad.exe / C:\\...）",
            window,
            cx,
        );
        let gst_pargs_inp = self.get_or_create_input(
            "gst-edit-prog-args",
            "启动参数（可选）",
            window,
            cx,
        );
        let gst_scmd_inp = self.get_or_create_input(
            "gst-edit-shell-cmd",
            "Shell 命令（支持 {{dir}} / {{file}} / {{clipboard}}）",
            window,
            cx,
        );
        let gst_stype_inp = self.get_or_create_input(
            "gst-edit-shell-type",
            "Shell 引擎（powershell / cmd / pwsh）",
            window,
            cx,
        );
        let gst_lua_inp = self.get_or_create_input(
            "gst-edit-lua",
            "Lua 脚本代码（如 t3k.toast('Hello')）",
            window,
            cx,
        );
        let gst_scope_proc_inp = self.get_or_create_input(
            "gst-scope-proc",
            "应用进程名（如 photoshop.exe / code.exe）",
            window,
            cx,
        );
        let gst_scope_name_inp = self.get_or_create_input(
            "gst-scope-name",
            "规则显示名称（可选，留空自动使用进程名）",
            window,
            cx,
        );

        let live_search = gst_search_inp.read(cx).value().to_string();
        if live_search != self.gesture_search_query {
            self.gesture_search_query = live_search;
        }

        let paused = self
            .domains
            .get("gesture")
            .and_then(|v| v.get("paused"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        // 精确按 gesture_active_profile_name（默认 "default"）定位当前 Profile，绝不盲取 [0]
        let active_profile_idx = self
            .gesture_profiles
            .iter()
            .position(|p| {
                p.get("name").and_then(Value::as_str) == Some(self.gesture_active_profile_name.as_str())
            })
            .or_else(|| {
                self.gesture_profiles
                    .iter()
                    .position(|p| p.get("name").and_then(Value::as_str) == Some("default"))
            })
            .or_else(|| if self.gesture_profiles.is_empty() { None } else { Some(0) });

        let active_profile = active_profile_idx.and_then(|i| self.gesture_profiles.get(i)).cloned();
        let active_profile_name = active_profile
            .as_ref()
            .and_then(|p| p.get("name").and_then(Value::as_str))
            .unwrap_or(if self.gesture_active_profile_name.is_empty() {
                "default"
            } else {
                self.gesture_active_profile_name.as_str()
            })
            .to_string();
        let active_trigger_states = active_profile
            .as_ref()
            .and_then(|p| p.get("triggerStates"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mappings: Vec<Value> = active_profile
            .as_ref()
            .and_then(|p| p.get("mappings"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let total_mappings = mappings.len();

        let search_q = self.gesture_search_query.trim().to_ascii_lowercase();
        let filter_cat = self.gesture_filter_cat;
        let filtered_mappings: Vec<(usize, Value)> = mappings
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                let code = m.get("gestureCode").and_then(Value::as_str).unwrap_or("");
                if !gesture_mapping_matches_category(code, filter_cat) {
                    return false;
                }
                if search_q.is_empty() {
                    return true;
                }
                let action = m.get("action").unwrap_or(&Value::Null);
                let (aname, abdg, adet) = format_gesture_action_summary(action);
                let adesc = action.get("description").and_then(Value::as_str).unwrap_or("");
                let (pfx, track) = format_gesture_code_pretty(code);
                code.to_ascii_lowercase().contains(&search_q)
                    || pfx.to_ascii_lowercase().contains(&search_q)
                    || track.to_ascii_lowercase().contains(&search_q)
                    || aname.to_ascii_lowercase().contains(&search_q)
                    || abdg.to_ascii_lowercase().contains(&search_q)
                    || adet.to_ascii_lowercase().contains(&search_q)
                    || adesc.to_ascii_lowercase().contains(&search_q)
            })
            .map(|(i, m)| (i, m.clone()))
            .collect();

        let pro_preset_apps: Vec<Value> = self
            .domains
            .get("gesture")
            .and_then(|v| v.get("proRightClickPresetApps"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let running_procs = unique_running_processes(&self.open_windows);

        let cat_specs: &[(&'static str, &'static str)] = &[
            ("all", "全部"),
            ("right", "右键"),
            ("middle", "中键"),
            ("xbutton", "侧键"),
            ("edge", "边缘"),
            ("wheel", "滚轮"),
        ];

        // 供编辑器打开/重置按钮使用的输入框克隆
        let ed_code_toggle = gst_code_inp.clone();
        let ed_name_toggle = gst_name_inp.clone();
        let ed_desc_toggle = gst_desc_inp.clone();
        let ed_ks_toggle = gst_ks_inp.clone();
        let ed_bcmd_toggle = gst_bcmd_inp.clone();
        let ed_bparam_toggle = gst_bparam_inp.clone();
        let ed_ppath_toggle = gst_ppath_inp.clone();
        let ed_pargs_toggle = gst_pargs_inp.clone();
        let ed_scmd_toggle = gst_scmd_inp.clone();
        let ed_stype_toggle = gst_stype_inp.clone();
        let ed_lua_toggle = gst_lua_inp.clone();

        v_flex()
            .gap(px(14.0))
            // 1. 引擎运行与暂停状态卡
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
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("鼠标手势实时引擎状态"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(if paused {
                                        "当前已临时暂停手势识别，右键恢复原生拖拽"
                                    } else {
                                        "实时监听手势轨迹，支持分应用独立 Profile、17 项触发器与作用域避让"
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(if paused {
                                        status_pill(pal.warning, "已临时暂停", pal)
                                    } else {
                                        pulsing_status_pill("gst-live-dot", pal.success, "监听运行中", pal)
                                    })
                                    .child(
                                        std_button(
                                            "gst-toggle-pause",
                                            if paused { "恢复手势识别" } else { "临时暂停手势" },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon(if paused { "play" } else { "pause" }))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "gesture.togglePause",
                                                json!({}),
                                                "已切换鼠标手势引擎运行状态",
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    ),
            )
            // 2. 分应用 Profile 切换 + 手势规则全量管理工作台（支持筛选、搜索、调序、完整 CRUD）
            .child({
                let prof_name_for_save = active_profile_name.clone();
                let mappings_for_save = mappings.clone();
                let triggers_for_save = active_trigger_states.clone();
                let cur_code_preview = gst_code_inp.read(cx).value().to_string();
                let (prev_pfx, prev_track) = format_gesture_code_pretty(&cur_code_preview);
                let (cur_edge, cur_btn, cur_mods, _) = parse_gesture_code_parts(&cur_code_preview);

                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    // 顶栏：标题 + 新建手势按钮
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
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!(
                                        "手势规则映射 · {} ({}/{})",
                                        gesture_profile_display_name(&active_profile_name),
                                        filtered_mappings.len(),
                                        total_mappings
                                    ))),
                            )
                            .child(
                                std_button(
                                    "gst-toggle-editor",
                                    if self.gesture_editor_open { "收起手势编辑器" } else { "新建手势" },
                                    BTN_H_COMPACT,
                                )
                                .when(!self.gesture_editor_open, |b| b.primary())
                                .when(self.gesture_editor_open, |b| b.outline())
                                .icon(t3k_btn_icon(if self.gesture_editor_open { "x" } else { "plus" }))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.gesture_editor_open = !this.gesture_editor_open;
                                    this.gesture_editing_idx = None;
                                    if this.gesture_editor_open {
                                        this.gesture_edit_action_type = 0;
                                        this.gesture_edit_instant = false;
                                        this.gesture_edit_silent = false;
                                        ed_code_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        ed_name_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        ed_desc_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        ed_ks_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        ed_bcmd_toggle.update(cx, |s, cx| s.set_value("10", window, cx));
                                        ed_bparam_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        ed_ppath_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        ed_pargs_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        ed_scmd_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        ed_stype_toggle.update(cx, |s, cx| s.set_value("powershell", window, cx));
                                        ed_lua_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "gesture.setRecordingMode",
                                                json!({ "recording": true }),
                                            );
                                        }
                                    } else if is_ipc_connected() {
                                        call_rpc_fire_and_forget(
                                            "settings",
                                            "gesture.setRecordingMode",
                                            json!({ "recording": false }),
                                        );
                                    }
                                    cx.notify();
                                })),
                            ),
                    )
                    // Profile 切换芯片栏（按真实 name 匹配，默认选中 default）
                    .when(!self.gesture_profiles.is_empty(), |col| {
                        col.child(
                            h_flex()
                                .gap(px(6.0))
                                .flex_wrap()
                                .children(self.gesture_profiles.iter().enumerate().map(|(i, p)| {
                                    let pname = p.get("name").and_then(Value::as_str).unwrap_or("default").to_string();
                                    let mcnt = p.get("mappings").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                                    let active = pname == active_profile_name;
                                    let disp = format!("{} ({mcnt})", gesture_profile_display_name(&pname));
                                    let pname_clk = pname.clone();
                                    selectable_chip(
                                        SharedString::from(format!("gst-prof-{i}")),
                                        disp,
                                        active,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.gesture_active_profile_name = pname_clk.clone();
                                        this.selected_gesture_profile_idx = i;
                                        if this.gesture_editor_open {
                                            this.gesture_editor_open = false;
                                            this.gesture_editing_idx = None;
                                            if is_ipc_connected() {
                                                call_rpc_fire_and_forget(
                                                    "settings",
                                                    "gesture.setRecordingMode",
                                                    json!({ "recording": false }),
                                                );
                                            }
                                        }
                                        cx.notify();
                                    }))
                                })),
                        )
                    })
                    // 6 分类筛选 + 实时搜索框
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row().items_center().justify_between())
                            .gap(px(8.0))
                            .child(
                                segmented_track(pal).children(cat_specs.iter().map(|(cid, lbl)| {
                                    let active = self.gesture_filter_cat == *cid;
                                    let next_cat = *cid;
                                    segmented_item(
                                        SharedString::from(format!("gst-cat-{cid}")),
                                        *lbl,
                                        active,
                                        24.0,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.gesture_filter_cat = next_cat;
                                        cx.notify();
                                    }))
                                })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(180.0))
                                    .child(Input::new(&gst_search_inp).cleanable(true)),
                            ),
                    )
                    // 完整新增 / 编辑手势面板
                    .when(self.gesture_editor_open, |col| {
                        let code_in_1 = gst_code_inp.clone();
                        let code_in_2 = gst_code_inp.clone();
                        let code_in_3 = gst_code_inp.clone();
                        let code_in_save = gst_code_inp.clone();
                        let name_in_save = gst_name_inp.clone();
                        let name_in_bcmd = gst_name_inp.clone();
                        let desc_in_save = gst_desc_inp.clone();
                        let ks_in_quick = gst_ks_inp.clone();
                        let ks_in_save = gst_ks_inp.clone();
                        let bcmd_in_quick = gst_bcmd_inp.clone();
                        let bcmd_in_save = gst_bcmd_inp.clone();
                        let bparam_in_save = gst_bparam_inp.clone();
                        let ppath_in_save = gst_ppath_inp.clone();
                        let pargs_in_save = gst_pargs_inp.clone();
                        let scmd_in_save = gst_scmd_inp.clone();
                        let stype_in_quick = gst_stype_inp.clone();
                        let stype_in_save = gst_stype_inp.clone();
                        let lua_in_save = gst_lua_inp.clone();
                        let cur_atype = self.gesture_edit_action_type;
                        let is_edit = self.gesture_editing_idx.is_some();

                        let edge_chips: &[(Option<&'static str>, &'static str)] = &[
                            (None, "无边缘"),
                            (Some("top"), "上边缘"),
                            (Some("bottom"), "下边缘"),
                            (Some("left"), "左边缘"),
                            (Some("right"), "右边缘"),
                        ];
                        let btn_chips: &[(&'static str, &'static str)] = &[
                            ("right", "右键"),
                            ("middle", "中键"),
                            ("x1", "侧键X1"),
                            ("x2", "侧键X2"),
                            ("left", "左键"),
                        ];
                        let dir_chips: &[(&'static str, &'static str)] = &[
                            ("U", "↑ 上"),
                            ("D", "↓ 下"),
                            ("L", "← 左"),
                            ("R", "→ 右"),
                            ("UL", "↖ 左上"),
                            ("UR", "↗ 右上"),
                            ("DL", "↙ 左下"),
                            ("DR", "↘ 右下"),
                            ("WheelUp", "滚轮上"),
                            ("WheelDown", "滚轮下"),
                            ("Click", "单击"),
                        ];
                        let action_types: &[(i64, &'static str)] = &[
                            (0, "模拟快捷键"),
                            (2, "内置命令"),
                            (3, "运行程序"),
                            (4, "Shell 命令"),
                            (1, "Lua 脚本"),
                        ];

                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .p(px(12.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(10.0))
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
                                                .child(div().text_size(px(13.2)).font_weight(FontWeight::SEMIBOLD).child(if is_edit {
                                                    "编辑手势映射规则"
                                                } else {
                                                    "新建手势映射规则"
                                                }))
                                                .when(!prev_pfx.is_empty(), |r| r.child(micro_tag(prev_pfx, false, pal)))
                                                .child(kbd_cap(prev_track, pal)),
                                        )
                                        .child(
                                            std_button("gst-ed-cancel", "取消", BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.gesture_editor_open = false;
                                                    this.gesture_editing_idx = None;
                                                    if is_ipc_connected() {
                                                        call_rpc_fire_and_forget(
                                                            "settings",
                                                            "gesture.setRecordingMode",
                                                            json!({ "recording": false }),
                                                        );
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                // 触发前缀芯片（边缘 / 按键 / 修饰键）
                                .child(
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child("触发前缀（按键 / 边缘 / 修饰键）"))
                                        .child(
                                            h_flex()
                                                .gap(px(5.0))
                                                .flex_wrap()
                                                .children(btn_chips.iter().map(|(bid, blbl)| {
                                                    let cin = code_in_1.clone();
                                                    let b = *bid;
                                                    selectable_chip(
                                                        SharedString::from(format!("gst-pfx-b-{bid}")),
                                                        *blbl,
                                                        cur_btn == *bid,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |_, _, window, cx| {
                                                        let cur = cin.read(cx).value().to_string();
                                                        let next = set_gesture_code_prefix(&cur, None, Some(b), None);
                                                        cin.update(cx, |s, cx| s.set_value(next, window, cx));
                                                        cx.notify();
                                                    }))
                                                }))
                                                .children(edge_chips.iter().enumerate().map(|(ei, (eopt, elbl))| {
                                                    let cin = code_in_1.clone();
                                                    let eo = *eopt;
                                                    selectable_chip(
                                                        SharedString::from(format!("gst-pfx-e-{ei}")),
                                                        *elbl,
                                                        cur_edge == *eopt,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |_, _, window, cx| {
                                                        let cur = cin.read(cx).value().to_string();
                                                        let next = set_gesture_code_prefix(&cur, Some(eo), None, None);
                                                        cin.update(cx, |s, cx| s.set_value(next, window, cx));
                                                        cx.notify();
                                                    }))
                                                }))
                                                .children(["Ctrl", "Alt", "Shift"].into_iter().map(|m| {
                                                    let cin = code_in_1.clone();
                                                    selectable_chip(
                                                        SharedString::from(format!("gst-pfx-m-{m}")),
                                                        m,
                                                        cur_mods.contains(&m),
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |_, _, window, cx| {
                                                        let cur = cin.read(cx).value().to_string();
                                                        let next = set_gesture_code_prefix(&cur, None, None, Some(m));
                                                        cin.update(cx, |s, cx| s.set_value(next, window, cx));
                                                        cx.notify();
                                                    }))
                                                })),
                                        ),
                                )
                                // 方向快捷拼接按钮 + 清空
                                .child(
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child("方向轨迹快捷拼接（点击逐段追加）"))
                                        .child(
                                            h_flex()
                                                .gap(px(5.0))
                                                .flex_wrap()
                                                .children(dir_chips.iter().map(|(tok, lbl)| {
                                                    let cin = code_in_2.clone();
                                                    let t = *tok;
                                                    std_button(SharedString::from(format!("gst-dir-{tok}")), *lbl, BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |_, _, window, cx| {
                                                            let cur = cin.read(cx).value().to_string();
                                                            let next = append_gesture_direction(&cur, t);
                                                            cin.update(cx, |s, cx| s.set_value(next, window, cx));
                                                            cx.notify();
                                                        }))
                                                }))
                                                .child(
                                                    std_button("gst-dir-clear", "清空轨迹", BTN_H_COMPACT)
                                                        .ghost()
                                                        .on_click(cx.listener(move |_, _, window, cx| {
                                                            code_in_3.update(cx, |s, cx| s.set_value("", window, cx));
                                                            cx.notify();
                                                        })),
                                                ),
                                        ),
                                )
                                // 手势编码、动作名称、描述输入
                                .child(
                                    div()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row())
                                        .gap(px(8.0))
                                        .child(div().flex_1().child(Input::new(&gst_code_inp).cleanable(true)))
                                        .child(div().flex_1().child(Input::new(&gst_name_inp).cleanable(true)))
                                        .child(div().flex_1().child(Input::new(&gst_desc_inp).cleanable(true))),
                                )
                                // 5 种动作类型分段选择
                                .child(
                                    segmented_track(pal)
                                        .flex_wrap()
                                        .children(action_types.iter().map(|(tid, lbl)| {
                                            let active = cur_atype == *tid;
                                            let next_t = *tid;
                                            segmented_item(
                                                SharedString::from(format!("gst-at-{tid}")),
                                                *lbl,
                                                active,
                                                24.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.gesture_edit_action_type = next_t;
                                                cx.notify();
                                            }))
                                        })),
                                )
                                // 动作专属参数区
                                .child(match cur_atype {
                                    0 => {
                                        let quick_ks: &[&'static str] = &[
                                            "Alt+Left", "Alt+Right", "Ctrl+W", "Ctrl+Shift+T",
                                            "Ctrl+T", "Ctrl+C", "Ctrl+V", "Win+D", "Win+Tab", "Alt+F4",
                                        ];
                                        v_flex()
                                            .gap(px(6.0))
                                            .child(Input::new(&gst_ks_inp).cleanable(true))
                                            .child(
                                                h_flex()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .children(quick_ks.iter().enumerate().map(|(ki, k)| {
                                                        let ksin = ks_in_quick.clone();
                                                        let ks_val = (*k).to_string();
                                                        std_button(SharedString::from(format!("gst-qks-{ki}")), *k, BTN_H_COMPACT)
                                                            .outline()
                                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                                ksin.update(cx, |s, cx| s.set_value(ks_val.clone(), window, cx));
                                                                cx.notify();
                                                            }))
                                                    })),
                                            )
                                            .into_any_element()
                                    }
                                    2 => {
                                        let cur_bcmd_id = gst_bcmd_inp.read(cx).value().trim().parse::<i64>().unwrap_or(-1);
                                        v_flex()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .when(is_narrow, |d| d.flex_col())
                                                    .when(!is_narrow, |d| d.flex_row())
                                                    .gap(px(8.0))
                                                    .child(div().flex_1().child(Input::new(&gst_bcmd_inp).cleanable(true)))
                                                    .child(div().flex_1().child(Input::new(&gst_bparam_inp).cleanable(true))),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .children(QUICK_BUILTIN_COMMANDS.iter().map(|(cid, clbl)| {
                                                        let bin = bcmd_in_quick.clone();
                                                        let nin = name_in_bcmd.clone();
                                                        let id_val = *cid;
                                                        let lbl_val = *clbl;
                                                        selectable_chip(
                                                            SharedString::from(format!("gst-qbcmd-{cid}")),
                                                            format!("#{cid} {clbl}"),
                                                            cur_bcmd_id == *cid,
                                                            pal,
                                                        )
                                                        .on_click(cx.listener(move |_, _, window, cx| {
                                                            bin.update(cx, |s, cx| s.set_value(id_val.to_string(), window, cx));
                                                            if nin.read(cx).value().trim().is_empty() {
                                                                nin.update(cx, |s, cx| s.set_value(lbl_val, window, cx));
                                                            }
                                                            cx.notify();
                                                        }))
                                                    })),
                                            )
                                            .into_any_element()
                                    }
                                    3 => v_flex()
                                        .gap(px(6.0))
                                        .child(Input::new(&gst_ppath_inp).cleanable(true))
                                        .child(Input::new(&gst_pargs_inp).cleanable(true))
                                        .into_any_element(),
                                    4 => {
                                        let cur_sh = gst_stype_inp.read(cx).value().trim().to_ascii_lowercase();
                                        v_flex()
                                            .gap(px(6.0))
                                            .child(
                                                h_flex()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .children(["powershell", "cmd", "pwsh"].into_iter().map(|sh| {
                                                        let sin = stype_in_quick.clone();
                                                        selectable_chip(
                                                            SharedString::from(format!("gst-sh-{sh}")),
                                                            sh,
                                                            cur_sh == sh || (cur_sh.is_empty() && sh == "powershell"),
                                                            pal,
                                                        )
                                                        .on_click(cx.listener(move |_, _, window, cx| {
                                                            sin.update(cx, |s, cx| s.set_value(sh, window, cx));
                                                            cx.notify();
                                                        }))
                                                    })),
                                            )
                                            .child(Input::new(&gst_scmd_inp).cleanable(true))
                                            .into_any_element()
                                    }
                                    _ => v_flex()
                                        .gap(px(6.0))
                                        .child(Input::new(&gst_lua_inp).cleanable(true))
                                        .into_any_element(),
                                })
                                // 即时触发 & 静默执行开关 + 保存按钮
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(10.0))
                                        .child(
                                            h_flex()
                                                .gap(px(14.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(
                                                    h_flex()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(
                                                            Switch::new("gst-ed-instant")
                                                                .checked(self.gesture_edit_instant)
                                                                .on_change(cx.listener(|this, v, _, cx| {
                                                                    this.gesture_edit_instant = *v;
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child("即时触发")),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(
                                                            Switch::new("gst-ed-silent")
                                                                .checked(self.gesture_edit_silent)
                                                                .on_change(cx.listener(|this, v, _, cx| {
                                                                    this.gesture_edit_silent = *v;
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child("静默执行不弹提示")),
                                                ),
                                        )
                                        .child(
                                            std_button("gst-ed-save", if is_edit { "保存修改" } else { "添加到当前配置" }, BTN_H_STANDARD)
                                                .primary()
                                                .icon(t3k_btn_icon("check"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let code = code_in_save.read(cx).value().trim().to_string();
                                                    if code.is_empty() {
                                                        this.toast_text = Some(("请先拼接或输入手势轨迹编码（如 D-R / Middle+L）".into(), true));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let raw_name = name_in_save.read(cx).value().trim().to_string();
                                                    let desc = desc_in_save.read(cx).value().trim().to_string();
                                                    let atype = this.gesture_edit_action_type;
                                                    let action_obj = match atype {
                                                        0 => {
                                                            let ks = ks_in_save.read(cx).value().trim().to_string();
                                                            if ks.is_empty() {
                                                                this.toast_text = Some(("请填写要模拟发送的快捷键组合（如 Alt+Left / Ctrl+W）".into(), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let nm = if raw_name.is_empty() { ks.clone() } else { raw_name };
                                                            json!({
                                                                "type": 0,
                                                                "name": nm,
                                                                "description": desc,
                                                                "keyStroke": ks,
                                                            })
                                                        }
                                                        1 => {
                                                            let lua = lua_in_save.read(cx).value().trim().to_string();
                                                            if lua.is_empty() {
                                                                this.toast_text = Some(("请填写要执行的 Lua 脚本代码".into(), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let nm = if raw_name.is_empty() { "Lua 自动化脚本".to_string() } else { raw_name };
                                                            json!({
                                                                "type": 1,
                                                                "name": nm,
                                                                "description": desc,
                                                                "luaScript": lua,
                                                            })
                                                        }
                                                        2 => {
                                                            let b_str = bcmd_in_save.read(cx).value().trim().to_string();
                                                            let Ok(b_idx) = b_str.parse::<i64>() else {
                                                                this.toast_text = Some(("请选择或输入有效的内置命令编号（0-56）".into(), true));
                                                                cx.notify();
                                                                return;
                                                            };
                                                            if !(0..=56).contains(&b_idx) {
                                                                this.toast_text = Some(("内置命令编号超出合法范围（0-56）".into(), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let bparam = bparam_in_save.read(cx).value().trim().to_string();
                                                            let nm = if raw_name.is_empty() {
                                                                builtin_command_label(b_idx).to_string()
                                                            } else {
                                                                raw_name
                                                            };
                                                            let mut obj = json!({
                                                                "type": 2,
                                                                "name": nm,
                                                                "description": desc,
                                                                "builtinCmd": b_idx,
                                                            });
                                                            if !bparam.is_empty() {
                                                                if let Some(m) = obj.as_object_mut() {
                                                                    m.insert("builtinParam".into(), json!(bparam));
                                                                }
                                                            }
                                                            obj
                                                        }
                                                        3 => {
                                                            let ppath = ppath_in_save.read(cx).value().trim().to_string();
                                                            if ppath.is_empty() {
                                                                this.toast_text = Some(("请填写要运行的程序路径或命令名".into(), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let pargs = pargs_in_save.read(cx).value().trim().to_string();
                                                            let nm = if raw_name.is_empty() { ppath.clone() } else { raw_name };
                                                            json!({
                                                                "type": 3,
                                                                "name": nm,
                                                                "description": desc,
                                                                "programPath": ppath,
                                                                "programArgs": pargs,
                                                                "runMode": "always_new",
                                                            })
                                                        }
                                                        _ => {
                                                            let scmd = scmd_in_save.read(cx).value().trim().to_string();
                                                            if scmd.is_empty() {
                                                                this.toast_text = Some(("请填写要执行的 Shell 命令".into(), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let stype_raw = stype_in_save.read(cx).value().trim().to_ascii_lowercase();
                                                            let stype = match stype_raw.as_str() {
                                                                "cmd" => "cmd",
                                                                "pwsh" => "pwsh",
                                                                _ => "powershell",
                                                            };
                                                            let nm = if raw_name.is_empty() { "Shell 命令".to_string() } else { raw_name };
                                                            json!({
                                                                "type": 4,
                                                                "name": nm,
                                                                "description": desc,
                                                                "shellType": stype,
                                                                "shellCommand": scmd,
                                                                "shellWorkingDirMode": "context_window",
                                                                "shellWindowStyle": "normal",
                                                                "shellRunAsAdmin": false,
                                                                "shellUseWindowsTerminal": false,
                                                            })
                                                        }
                                                    };

                                                    let mut next_mappings = mappings_for_save.clone();
                                                    let keep_enabled = this
                                                        .gesture_editing_idx
                                                        .and_then(|ei| next_mappings.get(ei))
                                                        .and_then(|m| m.get("enabled"))
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    let new_entry = json!({
                                                        "enabled": keep_enabled,
                                                        "instantExecute": this.gesture_edit_instant,
                                                        "silentToast": this.gesture_edit_silent,
                                                        "gestureCode": code,
                                                        "action": action_obj,
                                                    });

                                                    if let Some(ei) = this.gesture_editing_idx.take() {
                                                        if ei < next_mappings.len() {
                                                            next_mappings[ei] = new_entry;
                                                        } else {
                                                            next_mappings.push(new_entry);
                                                        }
                                                    } else if let Some(pos) = next_mappings.iter().position(|m| {
                                                        m.get("gestureCode")
                                                            .and_then(Value::as_str)
                                                            .map(|c| c.eq_ignore_ascii_case(&code))
                                                            .unwrap_or(false)
                                                    }) {
                                                        next_mappings[pos] = new_entry;
                                                    } else {
                                                        next_mappings.push(new_entry);
                                                    }

                                                    this.gesture_editor_open = false;
                                                    if is_ipc_connected() {
                                                        call_rpc_fire_and_forget(
                                                            "settings",
                                                            "gesture.setRecordingMode",
                                                            json!({ "recording": false }),
                                                        );
                                                    }
                                                    this.invoke_host_action_and_refresh(
                                                        "gesture.updateProfile",
                                                        json!({
                                                            "name": prof_name_for_save,
                                                            "mappings": next_mappings,
                                                            "triggerStates": triggers_for_save,
                                                        }),
                                                        "已保存手势映射规则",
                                                        "gesture",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    // 全量手势映射列表（取消截断，准确解析 gestureCode + 嵌套 action）
                    .child(if filtered_mappings.is_empty() {
                        div()
                            .py(px(14.0))
                            .text_size(px(12.2))
                            .text_color(pal.text_muted)
                            .child(if total_mappings == 0 {
                                "当前配置暂无手势映射规则；点击右上角「新建手势」即可快速创建"
                            } else {
                                "当前筛选条件下没有匹配的手势规则"
                            })
                            .into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(filtered_mappings.into_iter().enumerate().map(|(row_idx, (orig_idx, m))| {
                                let code = m.get("gestureCode").and_then(Value::as_str).unwrap_or("").to_string();
                                let enabled = m.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                                let instant = m.get("instantExecute").and_then(Value::as_bool).unwrap_or(false);
                                let silent = m.get("silentToast").and_then(Value::as_bool).unwrap_or(false);
                                let action_val = m.get("action").cloned().unwrap_or_else(|| json!({}));
                                let (aname, abdg, adet) = format_gesture_action_summary(&action_val);
                                let adesc = action_val
                                    .get("description")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let (pfx, pretty_track) = format_gesture_code_pretty(&code);

                                let prof_sw = active_profile_name.clone();
                                let maps_sw = mappings.clone();
                                let trigs_sw = active_trigger_states.clone();
                                let prof_up = active_profile_name.clone();
                                let prof_dn = active_profile_name.clone();
                                let prof_del = active_profile_name.clone();
                                let maps_del = mappings.clone();
                                let trigs_del = active_trigger_states.clone();

                                // 供编辑回填的输入框克隆
                                let ed_code = gst_code_inp.clone();
                                let ed_name = gst_name_inp.clone();
                                let ed_desc = gst_desc_inp.clone();
                                let ed_ks = gst_ks_inp.clone();
                                let ed_bcmd = gst_bcmd_inp.clone();
                                let ed_bparam = gst_bparam_inp.clone();
                                let ed_ppath = gst_ppath_inp.clone();
                                let ed_pargs = gst_pargs_inp.clone();
                                let ed_scmd = gst_scmd_inp.clone();
                                let ed_stype = gst_stype_inp.clone();
                                let ed_lua = gst_lua_inp.clone();
                                let code_edit = code.clone();
                                let action_edit = action_val.clone();

                                div()
                                    .w_full()
                                    .px(px(6.0))
                                    .py(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .when(row_idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row().items_center().justify_between())
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(10.0))
                                            .items_center()
                                            .child(
                                                h_flex()
                                                    .gap(px(4.5))
                                                    .items_center()
                                                    .flex_shrink_0()
                                                    .when(!pfx.is_empty(), |r| r.child(micro_tag(pfx, false, pal)))
                                                    .child(kbd_cap(pretty_track, pal)),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(2.0))
                                                    .child(
                                                        h_flex()
                                                            .gap(px(6.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.8))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(if enabled { pal.text_primary } else { pal.text_muted })
                                                                    .child(aname),
                                                            )
                                                            .child(micro_tag(abdg, true, pal))
                                                            .when(instant, |r| r.child(micro_tag("即时", false, pal)))
                                                            .when(silent, |r| r.child(micro_tag("静默", false, pal))),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.8))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .truncate()
                                                            .child(if adesc.is_empty() {
                                                                adet
                                                            } else if adet.is_empty() {
                                                                adesc
                                                            } else {
                                                                format!("{adet} · {adesc}")
                                                            }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(4.5))
                                            .items_center()
                                            .flex_shrink_0()
                                            .child(
                                                Switch::new(SharedString::from(format!("gst-m-sw-{orig_idx}")))
                                                    .checked(enabled)
                                                    .on_change(cx.listener(move |this, next_en, _, cx| {
                                                        let mut next_maps = maps_sw.clone();
                                                        if let Some(obj) = next_maps.get_mut(orig_idx).and_then(Value::as_object_mut) {
                                                            obj.insert("enabled".into(), json!(*next_en));
                                                        }
                                                        this.invoke_host_action_and_refresh(
                                                            "gesture.updateProfile",
                                                            json!({
                                                                "name": prof_sw,
                                                                "mappings": next_maps,
                                                                "triggerStates": trigs_sw,
                                                            }),
                                                            if *next_en { "已启用该手势映射" } else { "已停用该手势映射" },
                                                            "gesture",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                std_button(SharedString::from(format!("gst-m-up-{orig_idx}")), "↑", BTN_H_COMPACT)
                                                    .ghost()
                                                    .disabled(orig_idx == 0)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if orig_idx > 0 {
                                                            this.invoke_host_action_and_refresh(
                                                                "gesture.reorderMappings",
                                                                json!({
                                                                    "profile": prof_up,
                                                                    "fromIndex": orig_idx,
                                                                    "toIndex": orig_idx - 1,
                                                                }),
                                                                "已上移手势顺序",
                                                                "gesture",
                                                                cx,
                                                            );
                                                        }
                                                    })),
                                            )
                                            .child(
                                                std_button(SharedString::from(format!("gst-m-dn-{orig_idx}")), "↓", BTN_H_COMPACT)
                                                    .ghost()
                                                    .disabled(orig_idx + 1 >= total_mappings)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if orig_idx + 1 < total_mappings {
                                                            this.invoke_host_action_and_refresh(
                                                                "gesture.reorderMappings",
                                                                json!({
                                                                    "profile": prof_dn,
                                                                    "fromIndex": orig_idx,
                                                                    "toIndex": orig_idx + 1,
                                                                }),
                                                                "已下移手势顺序",
                                                                "gesture",
                                                                cx,
                                                            );
                                                        }
                                                    })),
                                            )
                                            .child(
                                                icon_button(SharedString::from(format!("gst-m-ed-{orig_idx}")), "pencil", "编辑手势", BTN_H_COMPACT)
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.gesture_editing_idx = Some(orig_idx);
                                                        this.gesture_editor_open = true;
                                                        let at = action_edit.get("type").and_then(Value::as_i64).unwrap_or(0);
                                                        this.gesture_edit_action_type = at;
                                                        this.gesture_edit_instant = instant;
                                                        this.gesture_edit_silent = silent;
                                                        ed_code.update(cx, |s, cx| s.set_value(code_edit.clone(), window, cx));
                                                        ed_name.update(cx, |s, cx| {
                                                            s.set_value(
                                                                action_edit.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        ed_desc.update(cx, |s, cx| {
                                                            s.set_value(
                                                                action_edit.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        ed_ks.update(cx, |s, cx| {
                                                            s.set_value(
                                                                action_edit.get("keyStroke").and_then(Value::as_str).unwrap_or("").to_string(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        ed_bcmd.update(cx, |s, cx| {
                                                            let id_s = action_edit
                                                                .get("builtinCmd")
                                                                .and_then(Value::as_i64)
                                                                .map(|n| n.to_string())
                                                                .unwrap_or_else(|| "10".to_string());
                                                            s.set_value(id_s, window, cx)
                                                        });
                                                        ed_bparam.update(cx, |s, cx| {
                                                            s.set_value(
                                                                action_edit.get("builtinParam").and_then(Value::as_str).unwrap_or("").to_string(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        ed_ppath.update(cx, |s, cx| {
                                                            s.set_value(
                                                                action_edit.get("programPath").and_then(Value::as_str).unwrap_or("").to_string(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        ed_pargs.update(cx, |s, cx| {
                                                            s.set_value(
                                                                action_edit.get("programArgs").and_then(Value::as_str).unwrap_or("").to_string(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        ed_scmd.update(cx, |s, cx| {
                                                            s.set_value(
                                                                action_edit.get("shellCommand").and_then(Value::as_str).unwrap_or("").to_string(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        ed_stype.update(cx, |s, cx| {
                                                            s.set_value(
                                                                action_edit.get("shellType").and_then(Value::as_str).unwrap_or("powershell").to_string(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        ed_lua.update(cx, |s, cx| {
                                                            s.set_value(
                                                                action_edit.get("luaScript").and_then(Value::as_str).unwrap_or("").to_string(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        if is_ipc_connected() {
                                                            call_rpc_fire_and_forget(
                                                                "settings",
                                                                "gesture.setRecordingMode",
                                                                json!({ "recording": true }),
                                                            );
                                                        }
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                flat_trash_button(
                                                    SharedString::from(format!("gst-m-del-{orig_idx}")),
                                                    "删除此手势映射",
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next_maps = maps_del.clone();
                                                    if orig_idx < next_maps.len() {
                                                        next_maps.remove(orig_idx);
                                                    }
                                                    this.invoke_host_action_and_refresh(
                                                        "gesture.updateProfile",
                                                        json!({
                                                            "name": prof_del,
                                                            "mappings": next_maps,
                                                            "triggerStates": trigs_del,
                                                        }),
                                                        "已删除该手势映射",
                                                        "gesture",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    })
            })
            // 3. 17 项真实鼠标/边缘触发器总控（严格对接 gesture.setTriggerState 三态协议）
            .child({
                let prof_batch = active_profile_name.clone();
                elevated_card(pal)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .px(px(16.0))
                            .py(px(12.0))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .gap(px(1.5))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!(
                                        "17 项鼠标与屏幕边缘触发器（{}）",
                                        gesture_profile_display_name(&active_profile_name)
                                    )))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("按当前配置独立生效；支持手动启用/禁用或恢复自动默认")),
                            )
                            .child(
                                std_button("gst-trig-reset", "全部恢复默认", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "gesture.setTriggerBatch",
                                            json!({ "profile": prof_batch, "state": "default" }),
                                            "已恢复当前配置的全部触发器为默认状态",
                                            "gesture",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .children(GESTURE_TRIGGER_SPECS.iter().enumerate().map(|(i, (tid, lbl, cat_zh))| {
                        let (enabled, state_hint) = resolve_trigger_effective_enabled(
                            active_profile.as_ref(),
                            tid,
                            &mappings,
                        );
                        let trig_id = *tid;
                        let prof_t = active_profile_name.clone();
                        h_flex()
                            .h(px(36.0))
                            .px(px(16.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .hover(move |s| s.bg(pal.wash))
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(micro_tag(*cat_zh, false, pal))
                                    .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(pal.text_primary).child(*lbl)),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(div().text_size(px(11.8)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child(state_hint))
                                    .child(
                                        Switch::new(SharedString::from(format!("gst-trig-{i}")))
                                            .checked(enabled)
                                            .on_change(cx.listener(move |this, next_en, _, cx| {
                                                let state_str = if *next_en { "enabled" } else { "disabled" };
                                                // 乐观更新本地缓存的 triggerStates
                                                if let Some(prof) = this.gesture_profiles.iter_mut().find(|p| {
                                                    p.get("name").and_then(Value::as_str) == Some(prof_t.as_str())
                                                }) {
                                                    write_dotted_value(prof, &format!("triggerStates.{trig_id}"), json!(state_str));
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "gesture.setTriggerState",
                                                    json!({
                                                        "profile": prof_t,
                                                        "trigger": trig_id,
                                                        "state": state_str,
                                                    }),
                                                    format!("已更新触发器「{lbl}」"),
                                                    "gesture",
                                                    cx,
                                                );
                                                cx.notify();
                                            })),
                                    ),
                            )
                    }))
            })
            // 4. 分应用作用域规则管理（支持免打扰禁用 / 应用专属配置 / 运行中窗口快选）
            .child({
                let rules_now = self.gesture_scope_rules.clone();
                let proc_in_save = gst_scope_proc_inp.clone();
                let name_in_save = gst_scope_name_inp.clone();
                let proc_in_pick = gst_scope_proc_inp.clone();
                let name_in_pick = gst_scope_name_inp.clone();

                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .gap(px(1.5))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!(
                                        "分应用作用域规则 ({})",
                                        self.gesture_scope_rules.len()
                                    )))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("为特定软件设置手势免打扰，或克隆全局映射独立定制专属手势")),
                            )
                            .child(
                                std_button(
                                    "gst-toggle-add-scope",
                                    if self.gesture_add_scope_open { "收起表单" } else { "添加应用规则" },
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon(if self.gesture_add_scope_open { "x" } else { "plus" }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.gesture_add_scope_open = !this.gesture_add_scope_open;
                                    if this.gesture_add_scope_open && this.open_windows.is_empty() {
                                        this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                    }
                                    cx.notify();
                                })),
                            ),
                    )
                    .when(self.gesture_add_scope_open, |col| {
                        let rules_add = rules_now.clone();
                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .p(px(12.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(10.0))
                                .when(!running_procs.is_empty(), |box_col| {
                                    box_col.child(
                                        v_flex()
                                            .gap(px(5.0))
                                            .child(div().text_size(px(11.8)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child("快速点选当前正在运行的窗口进程："))
                                            .child(
                                                h_flex()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .children(running_procs.iter().enumerate().map(|(pi, (proc_n, wtitle))| {
                                                        let pin = proc_in_pick.clone();
                                                        let nin = name_in_pick.clone();
                                                        let p_val = proc_n.clone();
                                                        let t_val = if wtitle.is_empty() {
                                                            proc_n.clone()
                                                        } else {
                                                            wtitle.chars().take(24).collect()
                                                        };
                                                        std_button(
                                                            SharedString::from(format!("gst-sc-pick-{pi}")),
                                                            proc_n.clone(),
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .on_click(cx.listener(move |_, _, window, cx| {
                                                            pin.update(cx, |s, cx| s.set_value(p_val.clone(), window, cx));
                                                            nin.update(cx, |s, cx| s.set_value(t_val.clone(), window, cx));
                                                            cx.notify();
                                                        }))
                                                    })),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row())
                                        .gap(px(8.0))
                                        .child(div().flex_1().child(Input::new(&gst_scope_proc_inp).cleanable(true)))
                                        .child(div().flex_1().child(Input::new(&gst_scope_name_inp).cleanable(true))),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(8.0))
                                        .child(
                                            segmented_track(pal).children(
                                                [(1i64, "禁用手势（免打扰）"), (2i64, "应用专属手势配置")]
                                                    .into_iter()
                                                    .map(|(eff, lbl)| {
                                                        segmented_item(
                                                            SharedString::from(format!("gst-sc-eff-{eff}")),
                                                            lbl,
                                                            self.gesture_add_scope_effect == eff,
                                                            24.0,
                                                            pal,
                                                        )
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.gesture_add_scope_effect = eff;
                                                            cx.notify();
                                                        }))
                                                    }),
                                            ),
                                        )
                                        .child(
                                            std_button("gst-sc-save", "保存应用规则", BTN_H_STANDARD)
                                                .primary()
                                                .icon(t3k_btn_icon("check"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let raw_proc = proc_in_save.read(cx).value().trim().to_string();
                                                    let proc_norm = normalize_exe_name(&raw_proc);
                                                    if proc_norm.is_empty() {
                                                        this.toast_text = Some(("请输入或点选目标应用的进程名（如 photoshop.exe）".into(), true));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let raw_name = name_in_save.read(cx).value().trim().to_string();
                                                    let disp_name = if raw_name.is_empty() { proc_norm.clone() } else { raw_name };
                                                    let eff = if this.gesture_add_scope_effect == 2 { 2 } else { 1 };
                                                    let prof_name = if eff == 2 {
                                                        format!("app_{proc_norm}")
                                                    } else {
                                                        String::new()
                                                    };

                                                    // 选择专属配置时自动基于 default 克隆创建新 Profile
                                                    if eff == 2
                                                        && !this.gesture_profiles.iter().any(|p| {
                                                            p.get("name").and_then(Value::as_str) == Some(prof_name.as_str())
                                                        })
                                                    {
                                                        let default_p = this.gesture_profiles.iter().find(|p| {
                                                            p.get("name").and_then(Value::as_str) == Some("default")
                                                        });
                                                        let base_maps = default_p
                                                            .and_then(|p| p.get("mappings"))
                                                            .cloned()
                                                            .unwrap_or_else(|| json!([]));
                                                        let base_trigs = default_p
                                                            .and_then(|p| p.get("triggerStates"))
                                                            .cloned()
                                                            .unwrap_or_else(|| json!({}));
                                                        if is_ipc_connected() {
                                                            call_rpc_fire_and_forget(
                                                                "settings",
                                                                "gesture.updateProfile",
                                                                json!({
                                                                    "name": prof_name,
                                                                    "mappings": base_maps,
                                                                    "triggerStates": base_trigs,
                                                                }),
                                                            );
                                                        }
                                                    }

                                                    let mut next_rules = rules_add.clone();
                                                    let new_rule = json!({
                                                        "id": format!("scope_{}_{}", proc_norm.replace('.', "_"), next_rules.len() + 1),
                                                        "name": disp_name,
                                                        "enabled": true,
                                                        "processName": proc_norm,
                                                        "windowClass": "",
                                                        "matchMode": 0,
                                                        "effect": eff,
                                                        "profileName": prof_name,
                                                    });
                                                    if let Some(pos) = next_rules.iter().position(|r| {
                                                        r.get("processName")
                                                            .and_then(Value::as_str)
                                                            .map(|x| x.eq_ignore_ascii_case(&proc_norm))
                                                            .unwrap_or(false)
                                                    }) {
                                                        next_rules[pos] = new_rule;
                                                    } else {
                                                        next_rules.push(new_rule);
                                                    }

                                                    if eff == 2 {
                                                        this.gesture_active_profile_name = prof_name.clone();
                                                    }
                                                    this.gesture_add_scope_open = false;
                                                    proc_in_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    name_in_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.invoke_host_action_and_refresh(
                                                        "gesture.updateScopeRules",
                                                        json!({ "rules": next_rules }),
                                                        if eff == 2 {
                                                            format!("已为 {proc_norm} 创建专属手势配置并切换")
                                                        } else {
                                                            format!("已将 {proc_norm} 加入手势免打扰")
                                                        },
                                                        "gesture",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    .child(if self.gesture_scope_rules.is_empty() {
                        div()
                            .text_size(px(12.0))
                            .text_color(pal.text_muted)
                            .child("暂无分应用作用域规则；点击右上角「添加应用规则」可针对指定软件禁用手势或启用专属手势")
                            .into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(self.gesture_scope_rules.iter().enumerate().map(|(i, r)| {
                                let proc_name = r.get("processName").and_then(Value::as_str).unwrap_or("").to_string();
                                let win_cls = r.get("windowClass").and_then(Value::as_str).unwrap_or("").to_string();
                                let rname = r
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(if !proc_name.is_empty() { proc_name.as_str() } else { "作用域规则" })
                                    .to_string();
                                let eff = r.get("effect").and_then(Value::as_i64).unwrap_or(1);
                                let prof_ref = r.get("profileName").and_then(Value::as_str).unwrap_or("").to_string();
                                let eff_label = match eff {
                                    0 => "强制启用",
                                    2 => "应用专属配置",
                                    _ => "禁用免打扰",
                                };
                                let rules_toggle = rules_now.clone();
                                let rules_del = rules_now.clone();
                                let prof_jump = prof_ref.clone();
                                let proc_toggle = proc_name.clone();

                                h_flex()
                                    .min_h(px(38.0))
                                    .px(px(6.0))
                                    .py(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |row| row.border_t_1().border_color(pal.divider))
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
                                            .child(lucide_svg(if eff == 2 { "sliders-horizontal" } else { "shield" }, 14.0).text_color(if eff == 2 { pal.accent_text } else { pal.text_muted }))
                                            .child(div().text_size(px(12.6)).font_weight(FontWeight::SEMIBOLD).child(rname))
                                            .when(!proc_name.is_empty(), |row| row.child(micro_tag(proc_name, false, pal)))
                                            .when(!win_cls.is_empty(), |row| row.child(micro_tag(format!("类: {win_cls}"), false, pal)))
                                            .child(micro_tag(
                                                if eff == 2 && !prof_ref.is_empty() {
                                                    format!("{eff_label} ({prof_ref})")
                                                } else {
                                                    eff_label.to_string()
                                                },
                                                eff == 2,
                                                pal,
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(5.0))
                                            .items_center()
                                            .when(eff == 2 && !prof_jump.is_empty(), |row| {
                                                let pj = prof_jump.clone();
                                                row.child(
                                                    std_button(SharedString::from(format!("gst-sc-go-{i}")), "编辑专属手势", BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.gesture_active_profile_name = pj.clone();
                                                            this.toast_text = Some((format!("已切换至专属手势配置：{pj}"), false));
                                                            cx.notify();
                                                        })),
                                                )
                                            })
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("gst-sc-sw-{i}")),
                                                    if eff == 2 { "改为免打扰" } else { "改为专属配置" },
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let next_eff = if eff == 2 { 1 } else { 2 };
                                                    let next_prof = if next_eff == 2 {
                                                        if !prof_ref.is_empty() {
                                                            prof_ref.clone()
                                                        } else {
                                                            format!("app_{}", normalize_exe_name(&proc_toggle))
                                                        }
                                                    } else {
                                                        String::new()
                                                    };
                                                    if next_eff == 2
                                                        && !next_prof.is_empty()
                                                        && !this.gesture_profiles.iter().any(|p| {
                                                            p.get("name").and_then(Value::as_str) == Some(next_prof.as_str())
                                                        })
                                                    {
                                                        let default_p = this.gesture_profiles.iter().find(|p| {
                                                            p.get("name").and_then(Value::as_str) == Some("default")
                                                        });
                                                        let base_maps = default_p.and_then(|p| p.get("mappings")).cloned().unwrap_or_else(|| json!([]));
                                                        let base_trigs = default_p.and_then(|p| p.get("triggerStates")).cloned().unwrap_or_else(|| json!({}));
                                                        if is_ipc_connected() {
                                                            call_rpc_fire_and_forget(
                                                                "settings",
                                                                "gesture.updateProfile",
                                                                json!({
                                                                    "name": next_prof,
                                                                    "mappings": base_maps,
                                                                    "triggerStates": base_trigs,
                                                                }),
                                                            );
                                                        }
                                                    }
                                                    let mut next = rules_toggle.clone();
                                                    if let Some(obj) = next.get_mut(i).and_then(Value::as_object_mut) {
                                                        obj.insert("effect".into(), json!(next_eff));
                                                        obj.insert("profileName".into(), json!(next_prof));
                                                    }
                                                    if next_eff == 2 && !next_prof.is_empty() {
                                                        this.gesture_active_profile_name = next_prof;
                                                    }
                                                    this.invoke_host_action_and_refresh(
                                                        "gesture.updateScopeRules",
                                                        json!({ "rules": next }),
                                                        "已切换该应用的手势作用域策略",
                                                        "gesture",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                flat_trash_button(
                                                    SharedString::from(format!("gst-sc-del-{i}")),
                                                    "删除作用域规则",
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = rules_del.clone();
                                                    if i < next.len() {
                                                        next.remove(i);
                                                    }
                                                    this.invoke_host_action_and_refresh(
                                                        "gesture.updateScopeRules",
                                                        json!({ "rules": next }),
                                                        "已删除该作用域规则",
                                                        "gesture",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    })
            })
            // 5. 可折叠内置专业 CAD/3D 右键避让软件名单
            .when(!pro_preset_apps.is_empty(), |col| {
                let pro_cnt = pro_preset_apps.len();
                let expanded = self.gesture_pro_apps_expanded;
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(10.0))
                        .child(
                            h_flex()
                                .id("gst-pro-apps-toggle")
                                .cursor_pointer()
                                .items_center()
                                .justify_between()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.gesture_pro_apps_expanded = !this.gesture_pro_apps_expanded;
                                    cx.notify();
                                }))
                                .child(
                                    v_flex()
                                        .gap(px(1.5))
                                        .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(format!("内置专业 CAD / EDA / 3D 右键避让名单 ({pro_cnt} 款)")))
                                        .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("开启「专业软件自动避让右键」后，以下软件中右键视口旋转与建模菜单将零延迟直通")),
                                )
                                .child(lucide_svg(if expanded { "chevron-down" } else { "chevron-right" }, 15.0).text_color(pal.text_muted)),
                        )
                        .when(expanded, |card| {
                            card.child(flat_divider(pal)).child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(pro_preset_apps.into_iter().map(|app| {
                                        let disp = app.get("displayName").and_then(Value::as_str).unwrap_or("");
                                        let proc_n = app.get("processName").and_then(Value::as_str).unwrap_or("");
                                        let cat = app.get("category").and_then(Value::as_str).unwrap_or("");
                                        let cat_tag = match cat {
                                            "cad" => "CAD",
                                            "eda" => "EDA",
                                            "dcc3d" => "3D",
                                            _ => "专业",
                                        };
                                        micro_tag(
                                            if disp.is_empty() {
                                                format!("[{cat_tag}] {proc_n}")
                                            } else {
                                                format!("[{cat_tag}] {disp} ({proc_n})")
                                            },
                                            false,
                                            pal,
                                        )
                                    })),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 7. 屏幕触发角工作台 (hotcorner) — 中性 16:9 仿真桌面四角舞台 + 100% 真实 C++ 契约
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_hotcorner_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 严格解析 C++ hotcorner.getSettings 返回结构:
        // { actionType: "none" | "builtin" | "hotkey", commandIndex: i64, keyStroke: String }
        let corner_val = |key: &str| -> String {
            let Some(c) = self.domains.get("hotcorner").and_then(|v| v.pointer(&format!("/corners/{key}"))) else {
                return String::new();
            };
            if let Some(s) = c.as_str() {
                return match s.trim() {
                    "" => String::new(),
                    "capture" => "10".to_string(),
                    "search" => "16".to_string(),
                    "translate" | "quick_translate" => "31".to_string(),
                    other => other.to_string(),
                };
            }
            if let Some(obj) = c.as_object() {
                let at = obj.get("actionType").and_then(Value::as_str).unwrap_or("");
                if at == "none" {
                    return String::new();
                }
                if at == "hotkey" || at == "keystroke" {
                    let ks = obj
                        .get("keyStroke")
                        .or_else(|| obj.get("hotkey"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if !ks.is_empty() {
                        return format!("hotkey:{ks}");
                    }
                    return String::new();
                }
                if let Some(idx) = obj.get("commandIndex").and_then(Value::as_i64) {
                    if idx >= 0 {
                        return idx.to_string();
                    }
                }
                if let Some(cmd) = obj.get("command").and_then(Value::as_str) {
                    return match cmd.trim() {
                        "capture" => "10".to_string(),
                        "search" => "16".to_string(),
                        "translate" | "quick_translate" => "31".to_string(),
                        other => other.to_string(),
                    };
                }
            }
            String::new()
        };

        let label_for = |raw: &str| -> String {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return "未配置".into();
            }
            if let Some(ks) = trimmed.strip_prefix("hotkey:") {
                return if ks.is_empty() {
                    "未配置".into()
                } else {
                    format!("快捷键 · {ks}")
                };
            }
            if let Some((_, zh)) = HOTCORNER_PRESETS.iter().find(|(id, _)| *id == trimmed) {
                return (*zh).to_string();
            }
            if let Ok(idx) = trimmed.parse::<i64>() {
                if (0..=56).contains(&idx) {
                    return builtin_command_label(idx).to_string();
                }
            }
            trimmed.to_string()
        };

        let render_corner_pill = |cid: &'static str, title: &'static str, cx: &mut Context<Self>| {
            let active = self.selected_hotcorner == cid;
            let raw_val = corner_val(cid);
            let cur_lbl = label_for(&raw_val);
            let configured = !raw_val.is_empty();
            v_flex()
                .id(SharedString::from(format!("hc-stage-{cid}")))
                .px(px(12.0))
                .py(px(8.0))
                .min_w(px(152.0))
                .rounded(px(R_CONTROL))
                .cursor_pointer()
                .bg(pal.surface_bg)
                .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                .when(!active, |el| {
                    el.border_1()
                        .border_color(pal.border_subtle)
                        .hover(move |s| s.border_color(pal.border_strong))
                })
                .gap(px(1.5))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.selected_hotcorner = cid;
                    if let Some(ks) = raw_val.strip_prefix("hotkey:") {
                        let owned = ks.to_string();
                        this.hotcorner_keystroke_input.update(cx, |s, cx| s.set_value(owned, window, cx));
                    }
                    cx.notify();
                }))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(11.8))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if active { pal.accent_text } else { pal.text_muted })
                                .child(title),
                        )
                        .when(active, |r| {
                            r.child(div().size(px(6.0)).rounded(px(99.0)).bg(pal.accent))
                        }),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if configured { pal.text_primary } else { pal.text_muted })
                        .child(cur_lbl),
                )
        };

        let sel_corner = self.selected_hotcorner;
        let sel_title = match sel_corner {
            "topLeft" => "左上角",
            "topRight" => "右上角",
            "bottomLeft" => "左下角",
            _ => "右下角",
        };
        let sel_current = corner_val(sel_corner);
        let sel_active_hotkey = sel_current.strip_prefix("hotkey:").map(String::from);

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(14.0))
            .child(
                v_flex()
                    .gap(px(2.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("桌面四角可视化配置"))
                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("点击下方显示器任意角落，即可绑定内置功能或自定义系统组合键")),
            )
            .child(
                v_flex()
                    .items_center()
                    .child(
                        div()
                            .p(px(7.0))
                            .rounded(px(10.0))
                            .bg(if pal.dark { rgb(0x0B0B0D) } else { rgb(0x27272A) })
                            .border_1()
                            .border_color(hsla(0.0, 0.0, 1.0, 0.10))
                            .child(
                                v_flex()
                                    .w(px(500.0))
                                    .max_w_full()
                                    .h(px(196.0))
                                    .p(px(14.0))
                                    .justify_between()
                                    .rounded(px(6.0))
                                    .bg(if pal.dark { rgb(0x141518) } else { rgb(0xEFEFF1) })
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .justify_between()
                                            .child(render_corner_pill("topLeft", "左上角", cx))
                                            .child(render_corner_pill("topRight", "右上角", cx)),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .justify_between()
                                            .child(render_corner_pill("bottomLeft", "左下角", cx))
                                            .child(render_corner_pill("bottomRight", "右下角", cx)),
                                    ),
                            ),
                    ),
            )
            // 选中角落的动作选择网格（扁平细线分隔 + selectable_chip 零蓝块）
            .child(flat_divider(pal))
            .child(
                v_flex()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(format!("正在配置：{sel_title}")))
                            .child(micro_tag(format!("当前：{}", label_for(&sel_current)), !sel_current.is_empty(), pal)),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .children(HOTCORNER_PRESETS.iter().enumerate().map(|(i, (val, lbl))| {
                                let active = sel_current == *val;
                                let next_val = *val;
                                selectable_chip(
                                    SharedString::from(format!("hc-act-{sel_corner}-{i}")),
                                    *lbl,
                                    active,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let obj = if next_val.is_empty() {
                                        json!({ "actionType": "none", "commandIndex": -1, "keyStroke": "" })
                                    } else if let Ok(idx) = next_val.parse::<i64>() {
                                        json!({ "actionType": "builtin", "commandIndex": idx, "keyStroke": "" })
                                    } else {
                                        json!(next_val)
                                    };
                                    let dom = this.domains.entry("hotcorner".to_string()).or_insert_with(|| json!({}));
                                    write_dotted_value(dom, &format!("corners.{sel_corner}"), obj.clone());
                                    this.invoke_host_action_and_refresh(
                                        "hotcorner.updateSettings",
                                        json!({ "corners": { sel_corner: obj } }),
                                        format!("已将{sel_title}动作设为：{lbl}"),
                                        "hotcorner",
                                        cx,
                                    );
                                }))
                            })),
                    )
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child("快捷系统组合键："))
                                    .children(HOTCORNER_QUICK_HOTKEYS.iter().enumerate().map(|(qi, (ks, lbl))| {
                                        let active = sel_active_hotkey
                                            .as_deref()
                                            .map(|x| x.eq_ignore_ascii_case(ks))
                                            .unwrap_or(false);
                                        let ks_str = *ks;
                                        let lbl_str = *lbl;
                                        selectable_chip(
                                            SharedString::from(format!("hc-qhk-{sel_corner}-{qi}")),
                                            format!("{ks} ({lbl})"),
                                            active,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.hotcorner_keystroke_input.update(cx, |s, cx| s.set_value(ks_str, window, cx));
                                            let obj = json!({
                                                "actionType": "hotkey",
                                                "commandIndex": -1,
                                                "keyStroke": ks_str,
                                            });
                                            let dom = this.domains.entry("hotcorner".to_string()).or_insert_with(|| json!({}));
                                            write_dotted_value(dom, &format!("corners.{sel_corner}"), obj.clone());
                                            this.invoke_host_action_and_refresh(
                                                "hotcorner.updateSettings",
                                                json!({ "corners": { sel_corner: obj } }),
                                                format!("已为{sel_title}绑定组合键 {ks_str}（{lbl_str}）"),
                                                "hotcorner",
                                                cx,
                                            );
                                        }))
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(div().flex_1().child(Input::new(&self.hotcorner_keystroke_input).cleanable(true)))
                                    .child(
                                        std_button("hc-apply-ks", "绑定自定义组合键", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("keyboard"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let ks = this.hotcorner_keystroke_input.read(cx).value().trim().to_string();
                                                if ks.is_empty() {
                                                    this.toast_text = Some(("请输入要绑定的自定义组合键（如 Win+Tab / Ctrl+Shift+Escape）".into(), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                // C++ parseHotCornerCommand 严格协议：actionType="hotkey", keyStroke=ks
                                                let obj = json!({
                                                    "actionType": "hotkey",
                                                    "commandIndex": -1,
                                                    "keyStroke": ks,
                                                });
                                                let dom = this.domains.entry("hotcorner".to_string()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, &format!("corners.{sel_corner}"), obj.clone());
                                                this.invoke_host_action_and_refresh(
                                                    "hotcorner.updateSettings",
                                                    json!({ "corners": { sel_corner: obj } }),
                                                    format!("已为{sel_title}绑定快捷键 {ks}"),
                                                    "hotcorner",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 8. 快捷短语工作台 (text_expander) — CRUD + 15 动态宏一键插入 + 导入导出
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_text_expander_workbench(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let q = self.te_filter.trim().to_ascii_lowercase();
        let filtered: Vec<&Value> = self
            .te_rules
            .iter()
            .filter(|r| {
                if q.is_empty() {
                    return true;
                }
                let trig = r.get("trigger").and_then(Value::as_str).unwrap_or("");
                let rep = r.get("replacement").and_then(Value::as_str).unwrap_or("");
                let lbl = r.get("label").and_then(Value::as_str).unwrap_or("");
                trig.to_ascii_lowercase().contains(&q)
                    || rep.to_ascii_lowercase().contains(&q)
                    || lbl.to_ascii_lowercase().contains(&q)
            })
            .collect();

        v_flex()
            .gap(px(16.0))
            // 顶部工具栏
            .child(
                h_flex()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(div().flex_1().min_w(px(200.0)).child(Input::new(&self.te_search_input).cleanable(true)))
                    .child(
                        std_button(
                            "te-toggle-form",
                            if self.te_form_open { "收起编辑表单" } else { "新建快捷短语" },
                            BTN_H_STANDARD,
                        )
                        .when(!self.te_form_open, |b| b.primary())
                        .when(self.te_form_open, |b| b.outline())
                        .icon(t3k_btn_icon("plus"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.te_form_open = !this.te_form_open;
                            if this.te_form_open {
                                this.te_editing_id = None;
                                this.te_trigger_input.update(cx, |s, cx| s.set_value("", window, cx));
                                this.te_replacement_input.update(cx, |s, cx| s.set_value("", window, cx));
                                this.te_label_input.update(cx, |s, cx| s.set_value("", window, cx));
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        std_button("te-export", "导出短语集", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("download"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some(("请从主程序启动以导出快捷短语规则集".into(), true));
                                    cx.notify();
                                    return;
                                }
                                let q = this.pending_action_results.clone();
                                let dirty = this.async_dirty.clone();
                                call_rpc("settings", "textExpander.exportRules", json!({}), move |v| {
                                    if let Ok(mut g) = q.lock() {
                                        g.push(("te_export".to_string(), v));
                                    }
                                    dirty.store(true, Ordering::Release);
                                });
                                this.notify_async_dirty();
                            })),
                    ),
            )
            // 内嵌新建/编辑短语表单 + 15 动态宏一键插入速查条
            .when(self.te_form_open, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(18.0))
                        .gap(px(12.0))
                        .child(div().text_size(px(14.5)).font_weight(FontWeight::BOLD).child(if self.te_editing_id.is_some() {
                            "编辑快捷短语规则"
                        } else {
                            "创建新的快捷短语规则"
                        }))
                        .child(
                            div()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row())
                                .gap(px(10.0))
                                .child(div().flex_1().child(Input::new(&self.te_trigger_input).cleanable(true)))
                                .child(div().flex_1().child(Input::new(&self.te_label_input).cleanable(true))),
                        )
                        .child(Input::new(&self.te_replacement_input).cleanable(true))
                        .child(
                            v_flex()
                                .gap(px(6.0))
                                .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_muted).child("15 枚动态宏模板（点击一键插入到展开正文）："))
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .children(TEXT_EXPANDER_MACROS.iter().enumerate().map(|(i, (tok, hint))| {
                                            let token_s = *tok;
                                            std_button(
                                                SharedString::from(format!("te-mac-{i}")),
                                                format!("{tok} {hint}"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let cur = this.te_replacement_input.read(cx).value().to_string();
                                                let next = format!("{cur}{token_s}");
                                                this.te_replacement_input.update(cx, |s, cx| s.set_value(next, window, cx));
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
                                    std_button("te-save-rule", "保存短语", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let trig = this.te_trigger_input.read(cx).value().trim().to_string();
                                            let rep = this.te_replacement_input.read(cx).value().to_string();
                                            let lbl = this.te_label_input.read(cx).value().trim().to_string();
                                            if trig.is_empty() || rep.is_empty() {
                                                this.toast_text = Some(("请填写触发缩写与展开内容".into(), true));
                                                cx.notify();
                                                return;
                                            }
                                            let mut payload = json!({
                                                "trigger": trig,
                                                "replacement": rep,
                                                "label": lbl,
                                                "enabled": true,
                                                "mode": 0,
                                            });
                                            if let Some(eid) = this.te_editing_id.take() {
                                                if let Some(o) = payload.as_object_mut() {
                                                    o.insert("id".into(), json!(eid));
                                                }
                                            }
                                            this.te_form_open = false;
                                            this.te_trigger_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.te_replacement_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.te_label_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.invoke_host_action_and_refresh(
                                                "textExpander.upsertRule",
                                                payload,
                                                "已保存快捷短语规则",
                                                "text_expander",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // 短语规则列表
            .child(section_heading(format!("我的快捷短语 ({})", filtered.len()), pal))
            .child(
                elevated_card(pal).overflow_hidden().child(if filtered.is_empty() {
                    div()
                        .p(px(20.0))
                        .text_size(px(12.5))
                        .text_color(pal.text_muted)
                        .child("暂无匹配的快捷短语；点击「新建快捷短语」可自由创建，如输入 ;date 自动展开今日日期")
                        .into_any_element()
                } else {
                    v_flex()
                        .children(filtered.into_iter().enumerate().map(|(idx, r)| {
                            let id = r.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                            let trig = r.get("trigger").and_then(Value::as_str).unwrap_or("").to_string();
                            let rep = r.get("replacement").and_then(Value::as_str).unwrap_or("").to_string();
                            let lbl = r.get("label").and_then(Value::as_str).unwrap_or("").to_string();
                            let enabled = r.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                            let hits = r.get("hitCount").and_then(Value::as_u64).unwrap_or(0);
                            let id_t = id.clone();
                            let id_e = id.clone();
                            let id_d = id.clone();
                            let trig_e = trig.clone();
                            let rep_e = rep.clone();
                            let lbl_e = lbl.clone();

                            h_flex()
                                .w_full()
                                .px(px(16.0))
                                .py(px(10.0))
                                .when(idx > 0, |row| row.border_t_1().border_color(pal.divider))
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(220.0))
                                        .gap(px(2.5))
                                        .child(
                                            h_flex()
                                                .gap(px(7.0))
                                                .items_center()
                                                .child(kbd_cap(trig, pal))
                                                .when(!lbl.is_empty(), |r| {
                                                    r.child(div().text_size(px(12.8)).font_weight(FontWeight::SEMIBOLD).child(lbl))
                                                })
                                                .child(div().text_size(px(11.5)).text_color(pal.text_muted).child(format!("命中 {hits} 次"))),
                                        )
                                        .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(rep)),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            Switch::new(SharedString::from(format!("te-sw-{idx}")))
                                                .checked(enabled)
                                                .on_change(cx.listener(move |this, next_en, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "textExpander.toggleRule",
                                                        json!({ "id": id_t, "enabled": *next_en }),
                                                        if *next_en { "已启用短语规则" } else { "已暂停短语规则" },
                                                        "text_expander",
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            icon_button(SharedString::from(format!("te-ed-{idx}")), "pencil", "编辑短语", BTN_H_COMPACT)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.te_editing_id = Some(id_e.clone());
                                                    this.te_form_open = true;
                                                    this.te_trigger_input.update(cx, |s, cx| s.set_value(trig_e.clone(), window, cx));
                                                    this.te_replacement_input.update(cx, |s, cx| s.set_value(rep_e.clone(), window, cx));
                                                    this.te_label_input.update(cx, |s, cx| s.set_value(lbl_e.clone(), window, cx));
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("te-dl-{idx}")),
                                                "删除短语",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "textExpander.deleteRule",
                                                    json!({ "id": id_d }),
                                                    "已删除快捷短语规则",
                                                    "text_expander",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                        }))
                        .into_any_element()
                }),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 9. 窗口管理工作台 (window_manager) — 16:9 SnapZones 舞台 + Workspaces + 实时遥测
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_window_manager_stage(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let layouts: Vec<SnapLayoutModel> = self
            .domains
            .get("window_manager")
            .and_then(extract_snap_layouts_array)
            .map(|arr| {
                arr.iter()
                    .map(|l| SnapLayoutModel {
                        id: l.get("id").and_then(Value::as_str).unwrap_or("").into(),
                        name: l.get("name").and_then(Value::as_str).unwrap_or("未命名布局").into(),
                        kind: l.get("type").and_then(Value::as_str).unwrap_or("grid").into(),
                        zones: resolve_snap_layout_zones(l),
                    })
                    .filter(|l| !l.zones.is_empty())
                    .collect()
            })
            .filter(|v: &Vec<SnapLayoutModel>| !v.is_empty())
            .unwrap_or_else(default_demo_snap_layouts);

        let active_layout = layouts
            .iter()
            .find(|l| l.id == self.selected_snap_layout_id)
            .or_else(|| layouts.first())
            .cloned();

        let saved_workspaces: Vec<Value> = self
            .domains
            .get("window_manager")
            .and_then(|v| v.pointer("/settings/workspaces/items").or_else(|| v.pointer("/settings/workspaces/list")))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        v_flex()
            .gap(px(14.0))
            // 1. WindowKit 独立进程状态卡 + 4 枚扁平遥测 KPI（彻底去除盒中套盒）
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
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("WindowKit 独立纯 Rust 窗口引擎"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("进程物理隔离，关闭时 0 MB 内存与零钩子驻留")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(if self.wm_running {
                                        pulsing_status_pill("wm-live-dot", pal.success, "子进程在线", pal)
                                    } else if self.wm_enabled {
                                        status_pill(pal.accent, "按需待机", pal)
                                    } else {
                                        status_pill(pal.text_muted, "已停用 (0 MB)", pal)
                                    })
                                    .child(
                                        Switch::new("wm-master-toggle")
                                            .checked(self.wm_enabled)
                                            .on_change(cx.listener(|this, checked, _, cx| {
                                                this.wm_enabled = *checked;
                                                this.invoke_host_action_and_refresh(
                                                    "windowManager.updateSettings",
                                                    json!({ "enabled": *checked }),
                                                    if *checked { "已启用 WindowKit 窗口引擎" } else { "已停用 WindowKit 窗口引擎" },
                                                    "window_manager",
                                                    cx,
                                                );
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(metric_tile("进程 PID", if self.wm_pid > 0 { self.wm_pid.to_string() } else { "按需拉起".into() }, None, false, pal))
                    .child(metric_tile("物理工作集", format!("{:.1} MB", self.wm_ram_mb), None, false, pal))
                    .child(metric_tile("可用分屏模板", format!("{} 套", layouts.len()), None, true, pal))
                    .child(metric_tile("当前分区数", format!("{} 区", active_layout.as_ref().map(|l| l.zones.len()).unwrap_or(0)), None, false, pal)),
            )
            // 2. SnapZones 低饱和中性拓扑预览舞台（点击模板真实持久化 activeLayoutId）
            .when(self.active_sub_tab == "snap_zones" || self.active_sub_tab.is_empty(), |col| {
                let stage_w = if is_narrow { 420.0f32 } else { 520.0f32 };
                let stage_h = if is_narrow { 188.0f32 } else { 224.0f32 };
                col.child(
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
                                        .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!(
                                            "实时分屏拓扑：{}",
                                            active_layout.as_ref().map(|l| l.name.as_str()).unwrap_or("三列主屏")
                                        )))
                                        .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("点击下方布局模板即时保存生效，支持拉起全屏 1:1 交互式画布编辑器")),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .child(
                                            std_button("preview-snap-zones", "预览叠层", BTN_H_STANDARD)
                                                .outline()
                                                .icon(t3k_btn_icon("eye"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "windowManager.execAction",
                                                        json!({ "action": canonical_wm_action("show_zones_preview") }),
                                                        "已在当前屏幕触发 SnapZones 分屏叠层预览",
                                                        "window_manager",
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            std_button("open-snap-editor", "启动 1:1 全屏编辑器", BTN_H_STANDARD)
                                                .primary()
                                                .icon(t3k_btn_icon("layout-grid"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "windowManager.execAction",
                                                        json!({ "action": canonical_wm_action("open_layout_editor") }),
                                                        "已拉起 WindowKit 1:1 全屏桌面分屏编辑器",
                                                        "window_manager",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            v_flex()
                                .items_center()
                                .child(
                                    div()
                                        .p(px(7.0))
                                        .rounded(px(10.0))
                                        .bg(if pal.dark { rgb(0x0B0B0D) } else { rgb(0x27272A) })
                                        .border_1()
                                        .border_color(hsla(0.0, 0.0, 1.0, 0.10))
                                        .child(
                                            div()
                                                .relative()
                                                .w(px(stage_w))
                                                .h(px(stage_h))
                                                .rounded(px(6.0))
                                                .bg(if pal.dark { rgb(0x141518) } else { rgb(0xEFEFF1) })
                                                .overflow_hidden()
                                                .when_some(active_layout.clone(), |stage, lay| {
                                                    stage.children(lay.zones.into_iter().map(|z| {
                                                        let gap = 5.0f32;
                                                        let x = z.x_pct * stage_w + gap;
                                                        let y = z.y_pct * stage_h + gap;
                                                        let w = (z.w_pct * stage_w - gap * 2.0).max(28.0);
                                                        let h = (z.h_pct * stage_h - gap * 2.0).max(28.0);
                                                        let fill_col = if pal.dark {
                                                            hsla(0.0, 0.0, 1.0, 0.055)
                                                        } else {
                                                            hex_alpha(0x1B1B1B, 0x0A)
                                                        };
                                                        div()
                                                            .absolute()
                                                            .left(px(x))
                                                            .top(px(y))
                                                            .w(px(w))
                                                            .h(px(h))
                                                            .rounded(px(R_CONTROL))
                                                            .bg(fill_col)
                                                            .border_1()
                                                            .border_color(pal.border_strong)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                div()
                                                                    .px(px(8.0))
                                                                    .py(px(2.5))
                                                                    .rounded(px(R_CHIP))
                                                                    .bg(pal.surface_bg)
                                                                    .border_1()
                                                                    .border_color(pal.border_subtle)
                                                                    .text_size(px(11.8))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(pal.text_primary)
                                                                    .child(format!("分区 #{}", z.index)),
                                                            )
                                                    }))
                                                }),
                                        ),
                                )
                                .child(div().w(px(48.0)).h(px(8.0)).bg(if pal.dark { rgb(0x27272A) } else { rgb(0x52525B) }))
                                .child(div().w(px(100.0)).h(px(4.0)).rounded(px(99.0)).bg(if pal.dark { rgb(0x3F3F46) } else { rgb(0x71717A) })),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .flex_wrap()
                                .children(layouts.into_iter().map(|lay| {
                                    let active = active_layout.as_ref().map(|a| a.id == lay.id).unwrap_or(false);
                                    let lid = lay.id.clone();
                                    let lname = lay.name.clone();
                                    selectable_chip(
                                        SharedString::from(format!("snap-lay-{}", lay.id)),
                                        format!("{} · {}区", lay.name, lay.zones.len()),
                                        active,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_snap_layout_id = lid.clone();
                                        let dom = this.domains.entry("window_manager".to_string()).or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "settings.snapZones.activeLayoutId", json!(lid));
                                        this.invoke_host_action_and_refresh(
                                            "windowManager.updateSettings",
                                            json!({ "settings": { "snapZones": { "activeLayoutId": lid } } }),
                                            format!("已应用分屏布局模板：{lname}"),
                                            "window_manager",
                                            cx,
                                        );
                                        cx.notify();
                                    }))
                                })),
                        ),
                )
            })
            // 3. Workspaces 快照捕获与已保存列表（扁平无嵌套行）
            .when(self.active_sub_tab == "workspaces", |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("快速捕获当前桌面为工作区快照"))
                                .child(
                                    std_button("open-ws-hub", "打开工作区中枢", BTN_H_COMPACT)
                                        .outline()
                                        .icon(t3k_btn_icon("app-window"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "windowManager.execAction",
                                                json!({ "action": canonical_wm_action("open_workspace_hub") }),
                                                "已打开工作区快速中枢".into(),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .child(div().flex_1().child(Input::new(&self.workspace_name_input).cleanable(true)))
                                .child({
                                    let ws_next_num = saved_workspaces.len() + 1;
                                    std_button("ws-capture-btn", "立即快照捕获", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if !is_ipc_connected() {
                                                this.toast_text = Some(("当前为独立预览模式，请从主程序启动以捕获工作区快照".into(), true));
                                                cx.notify();
                                                return;
                                            }
                                            let name = this.workspace_name_input.read(cx).value().trim().to_string();
                                            let final_name = if name.is_empty() {
                                                format!("工作区快照 #{ws_next_num}")
                                            } else {
                                                name
                                            };
                                            this.workspace_name_input.update(cx, |s, cx| s.set_value("", window, cx));
                                            let q = this.pending_action_results.clone();
                                            let dirty = this.async_dirty.clone();
                                            call_rpc(
                                                "settings",
                                                "windowManager.captureWorkspace",
                                                json!({ "name": final_name }),
                                                move |v| {
                                                    if let Ok(mut g) = q.lock() {
                                                        g.push(("ws_capture_save".to_string(), v));
                                                    }
                                                    dirty.store(true, Ordering::Release);
                                                },
                                            );
                                            this.notify_async_dirty();
                                        }))
                                }),
                        )
                        .when(!saved_workspaces.is_empty(), |card| {
                            card.child(
                                v_flex()
                                    .child(flat_divider(pal))
                                    .children(saved_workspaces.into_iter().enumerate().map(|(i, ws)| {
                                        let wsid = ws.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                        let name = ws.get("name").and_then(Value::as_str).unwrap_or("未命名工作区").to_string();
                                        let app_cnt = ws.get("apps").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                                        let wsid_run = wsid.clone();
                                        let name_run = name.clone();
                                        h_flex()
                                            .px(px(6.0))
                                            .py(px(8.0))
                                            .rounded(px(R_CONTROL))
                                            .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                            .hover(move |s| s.bg(pal.wash))
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                v_flex()
                                                    .gap(px(1.5))
                                                    .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).child(name))
                                                    .child(div().text_size(px(11.8)).text_color(pal.text_muted).child(format!("包含 {app_cnt} 个应用窗口"))),
                                            )
                                            .child(
                                                std_button(SharedString::from(format!("ws-launch-{i}")), "一键启动", BTN_H_COMPACT)
                                                    .outline()
                                                    .icon(t3k_btn_icon("play"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.invoke_host_action(
                                                            "windowManager.execAction",
                                                            json!({ "action": "launch_workspace", "workspaceId": wsid_run }),
                                                            format!("正在启动工作区「{name_run}」..."),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                    })),
                            )
                        }),
                )
            })
            // 4. Quick Switch 体验按钮
            .when(self.active_sub_tab == "quick_switch", |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("快速体验 Quick Switch 原生切窗"))
                                .child(
                                    std_button("qs-try-now", "立即呼出 Quick Switch", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("layers"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "windowManager.execAction",
                                                json!({ "action": canonical_wm_action("open_quick_switch") }),
                                                "已呼出 Quick Switch 窗口速切面板".into(),
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 10. 键盘映射工作台 (keyboard_remapper) — 全局/分应用 3 页签 + 6 类动作完整 CRUD + 透传/排除名单
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_keyboard_remapper_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 动态惰性输入框（严格使用 get_or_create_input，含 rm_browse_program 约定的 "rm-new-prog-path"）
        let rm_prof_name_inp = self.get_or_create_input(
            "rm-add-prof-name",
            "应用名称（如 VS Code / Chrome / Figma）",
            window,
            cx,
        );
        let rm_prof_proc_inp = self.get_or_create_input(
            "rm-add-prof-proc",
            "进程名（如 code.exe / chrome.exe）",
            window,
            cx,
        );
        let rm_label_inp = self.get_or_create_input(
            "rm-new-label",
            "规则备注说明（可选）",
            window,
            cx,
        );
        let rm_cmd_param_inp = self.get_or_create_input(
            "rm-new-cmd-param",
            "可选命令参数（如分屏布局 ID / 工作区 ID）",
            window,
            cx,
        );
        let rm_prog_path_inp = self.get_or_create_input(
            "rm-new-prog-path",
            "可执行程序或脚本路径（如 C:\\Windows\\notepad.exe）",
            window,
            cx,
        );
        let rm_prog_args_inp = self.get_or_create_input(
            "rm-new-prog-args",
            "启动参数（可选）",
            window,
            cx,
        );
        let rm_prog_dir_inp = self.get_or_create_input(
            "rm-new-prog-workdir",
            "工作目录（可选，留空自动跟随程序目录）",
            window,
            cx,
        );
        let rm_pt_inp = self.get_or_create_input(
            "rm-passthrough-input",
            "全局透传快捷键（如 F1 / Ctrl+Alt+A / PrintScreen）",
            window,
            cx,
        );

        let rm_dom = self.domains.get("keyboard_remapper");
        let breaker_tripped = rm_dom
            .and_then(|v| v.get("circuitBreakerTripped"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let global_key_rules: Vec<Value> = rm_dom
            .and_then(|v| v.get("keyRules"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let global_sc_rules: Vec<Value> = rm_dom
            .and_then(|v| v.get("shortcutRules"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let global_caps_rules: Vec<Value> = rm_dom
            .and_then(|v| v.pointer("/capsLayer/rules"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let app_profiles: Vec<Value> = rm_dom
            .and_then(|v| v.get("appProfiles"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let passthrough_shortcuts: Vec<String> = rm_dom
            .and_then(|v| v.get("passthroughShortcuts"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();
        let excluded_apps: Vec<String> = rm_dom
            .and_then(|v| v.get("excludedApps"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();

        let scope_idx = if self.rm_selected_profile_idx <= app_profiles.len() {
            self.rm_selected_profile_idx
        } else {
            0
        };
        let active_tab = match self.rm_active_tab {
            "key" => "key",
            "shortcut" => "shortcut",
            _ => "caps",
        };
        let (scope_key_rules, scope_sc_rules, scope_caps_rules) = if scope_idx == 0 {
            (
                global_key_rules.clone(),
                global_sc_rules.clone(),
                global_caps_rules.clone(),
            )
        } else {
            let p = &app_profiles[scope_idx - 1];
            (
                p.get("keyRules").and_then(Value::as_array).cloned().unwrap_or_default(),
                p.get("shortcutRules").and_then(Value::as_array).cloned().unwrap_or_default(),
                p.get("capsRules").and_then(Value::as_array).cloned().unwrap_or_default(),
            )
        };
        let active_rules: Vec<Value> = match active_tab {
            "key" => scope_key_rules.clone(),
            "shortcut" => scope_sc_rules.clone(),
            _ => scope_caps_rules.clone(),
        };
        let global_total_cnt = global_key_rules.len() + global_sc_rules.len() + global_caps_rules.len();
        let running_procs = unique_running_processes(&self.open_windows);

        let presets: &[(&'static str, &'static str, &'static str)] = &[
            ("arrows_ijkl", "经典 IJKL 方向层", "CapsLock + I/J/K/L 上左下右，贴合右手自然落位"),
            ("arrows_vim", "Vim HJKL 方向层", "CapsLock + H/J/K/L 左下上右，专业编辑器肌肉记忆"),
            ("arrows_esdf", "人体工学 ESDF 方向层", "CapsLock + E/S/D/F 左手单手操控方向，兼容游戏手型"),
        ];

        // 统一根据 (scope_idx, active_tab) 构造 keyboardRemapper.updateSettings 载荷
        fn build_remap_rules_patch(s_idx: usize, tab: &str, next_rules: Vec<Value>, profs: &[Value]) -> Value {
            if s_idx == 0 {
                match tab {
                    "key" => json!({ "keyRules": next_rules }),
                    "shortcut" => json!({ "shortcutRules": next_rules }),
                    _ => json!({ "capsLayer": { "rules": next_rules } }),
                }
            } else {
                let mut next_profs = profs.to_vec();
                let tab_key = match tab {
                    "key" => "keyRules",
                    "shortcut" => "shortcutRules",
                    _ => "capsRules",
                };
                if let Some(obj) = next_profs.get_mut(s_idx - 1).and_then(Value::as_object_mut) {
                    obj.insert(tab_key.to_string(), json!(next_rules));
                }
                json!({ "appProfiles": next_profs })
            }
        }

        let prof_name_pick = rm_prof_name_inp.clone();
        let prof_proc_pick = rm_prof_proc_inp.clone();
        let prof_name_save = rm_prof_name_inp.clone();
        let prof_proc_save = rm_prof_proc_inp.clone();
        let profs_add = app_profiles.clone();

        v_flex()
            .gap(px(14.0))
            // 熔断保护告警条（若触发）
            .when(breaker_tripped, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(14.0))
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
                                        .child(lucide_svg("circle-alert", 16.0).text_color(pal.danger))
                                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(pal.danger).child("键盘映射安全熔断器已触发（连续钩子异常），引擎已自动保护性暂停")),
                                )
                                .child(
                                    std_button("rm-breaker-recover", "重置并恢复引擎", BTN_H_COMPACT)
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "keyboardRemapper.updateSettings",
                                                json!({ "enabled": true }),
                                                "已重置安全熔断器并恢复键盘映射引擎",
                                                "keyboard_remapper",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // 1. 作用域切换栏（全局默认规则 + appProfiles 分应用专属配置）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .gap(px(1.5))
                                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("规则作用范围（全局 + 分应用覆写）"))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("为特定软件配置独立键位（如 VS Code / 浏览器 / IDE），同触发键自动优先于全局规则")),
                            )
                            .child(
                                std_button(
                                    "rm-toggle-add-prof",
                                    if self.rm_add_profile_open { "收起表单" } else { "添加应用配置" },
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon(if self.rm_add_profile_open { "x" } else { "plus" }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.rm_add_profile_open = !this.rm_add_profile_open;
                                    if this.rm_add_profile_open && this.open_windows.is_empty() {
                                        this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                    }
                                    cx.notify();
                                })),
                            ),
                    )
                    // 作用域芯片列表
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                selectable_chip(
                                    "rm-scope-global",
                                    format!("全局规则 ({global_total_cnt})"),
                                    scope_idx == 0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.rm_selected_profile_idx = 0;
                                    this.rm_new_rule_open = false;
                                    this.rm_editing_rule_id = None;
                                    cx.notify();
                                })),
                            )
                            .children(app_profiles.iter().enumerate().map(|(pi, p)| {
                                let pname = p
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                    .or_else(|| p.get("processName").and_then(Value::as_str))
                                    .unwrap_or("应用");
                                let pproc = p.get("processName").and_then(Value::as_str).unwrap_or("");
                                let pen = p.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                                let cnt = p.get("keyRules").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0)
                                    + p.get("shortcutRules").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0)
                                    + p.get("capsRules").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                                let lbl = if !pen {
                                    format!("{pname} ({pproc} · 已停用)")
                                } else {
                                    format!("{pname} ({cnt})")
                                };
                                selectable_chip(
                                    SharedString::from(format!("rm-scope-app-{pi}")),
                                    lbl,
                                    scope_idx == pi + 1,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.rm_selected_profile_idx = pi + 1;
                                    this.rm_new_rule_open = false;
                                    this.rm_editing_rule_id = None;
                                    cx.notify();
                                }))
                            })),
                    )
                    // 当前选中应用专属配置的启停与删除条
                    .when(scope_idx > 0, |col| {
                        let pidx = scope_idx - 1;
                        let p = &app_profiles[pidx];
                        let pname = p.get("name").and_then(Value::as_str).unwrap_or("应用").to_string();
                        let pproc = p.get("processName").and_then(Value::as_str).unwrap_or("").to_string();
                        let pen = p.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                        let profs_sw = app_profiles.clone();
                        let profs_del = app_profiles.clone();
                        col.child(flat_divider(pal)).child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(lucide_svg("app-window", 14.0).text_color(pal.accent_text))
                                        .child(div().text_size(px(12.8)).font_weight(FontWeight::SEMIBOLD).child(pname))
                                        .child(micro_tag(pproc, false, pal)),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child(if pen { "配置已启用" } else { "配置已暂停" }))
                                        .child(
                                            Switch::new(SharedString::from(format!("rm-prof-sw-{pidx}")))
                                                .checked(pen)
                                                .on_change(cx.listener(move |this, next_en, _, cx| {
                                                    let mut next = profs_sw.clone();
                                                    if let Some(obj) = next.get_mut(pidx).and_then(Value::as_object_mut) {
                                                        obj.insert("enabled".into(), json!(*next_en));
                                                    }
                                                    this.invoke_host_action_and_refresh(
                                                        "keyboardRemapper.updateSettings",
                                                        json!({ "appProfiles": next }),
                                                        if *next_en { "已启用该应用映射配置" } else { "已暂停该应用映射配置" },
                                                        "keyboard_remapper",
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("rm-prof-del-{pidx}")),
                                                "删除此应用配置",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = profs_del.clone();
                                                if pidx < next.len() {
                                                    next.remove(pidx);
                                                }
                                                this.rm_selected_profile_idx = 0;
                                                this.rm_new_rule_open = false;
                                                this.rm_editing_rule_id = None;
                                                this.invoke_host_action_and_refresh(
                                                    "keyboardRemapper.updateSettings",
                                                    json!({ "appProfiles": next }),
                                                    "已删除该应用专属映射配置",
                                                    "keyboard_remapper",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    // 内联添加应用配置表单（支持点选运行中窗口进程）
                    .when(self.rm_add_profile_open, |col| {
                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .p(px(12.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(8.0))
                                .when(!running_procs.is_empty(), |box_col| {
                                    box_col.child(
                                        v_flex()
                                            .gap(px(5.0))
                                            .child(div().text_size(px(11.8)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child("快速点选当前正在运行的窗口进程："))
                                            .child(
                                                h_flex()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .children(running_procs.iter().enumerate().map(|(wi, (proc_n, title))| {
                                                        let nin = prof_name_pick.clone();
                                                        let pin = prof_proc_pick.clone();
                                                        let p_val = proc_n.clone();
                                                        let t_val = if title.is_empty() {
                                                            proc_n.clone()
                                                        } else {
                                                            title.chars().take(24).collect()
                                                        };
                                                        std_button(
                                                            SharedString::from(format!("rm-prof-pick-{wi}")),
                                                            proc_n.clone(),
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .on_click(cx.listener(move |_, _, window, cx| {
                                                            nin.update(cx, |s, cx| s.set_value(t_val.clone(), window, cx));
                                                            pin.update(cx, |s, cx| s.set_value(p_val.clone(), window, cx));
                                                            cx.notify();
                                                        }))
                                                    })),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row().items_center())
                                        .gap(px(8.0))
                                        .child(div().flex_1().child(Input::new(&rm_prof_name_inp).cleanable(true)))
                                        .child(div().flex_1().child(Input::new(&rm_prof_proc_inp).cleanable(true)))
                                        .child(
                                            std_button("rm-prof-save-new", "创建配置", BTN_H_STANDARD)
                                                .primary()
                                                .icon(t3k_btn_icon("check"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let raw_proc = prof_proc_save.read(cx).value().trim().to_string();
                                                    let proc_norm = normalize_exe_name(&raw_proc);
                                                    if proc_norm.is_empty() {
                                                        this.toast_text = Some(("请填写或点选应用进程名（如 code.exe）".into(), true));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let raw_name = prof_name_save.read(cx).value().trim().to_string();
                                                    let disp_name = if raw_name.is_empty() { proc_norm.clone() } else { raw_name };
                                                    let mut next = profs_add.clone();
                                                    if let Some(existing_idx) = next.iter().position(|p| {
                                                        p.get("processName")
                                                            .and_then(Value::as_str)
                                                            .map(|x| x.eq_ignore_ascii_case(&proc_norm))
                                                            .unwrap_or(false)
                                                    }) {
                                                        this.rm_selected_profile_idx = existing_idx + 1;
                                                        this.rm_add_profile_open = false;
                                                        this.toast_text = Some((format!("已切换至现有应用配置：{proc_norm}"), false));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    next.push(json!({
                                                        "id": format!("app_{}_{}", proc_norm.replace('.', "_"), next.len() + 1),
                                                        "name": disp_name,
                                                        "processName": proc_norm,
                                                        "enabled": true,
                                                        "keyRules": [],
                                                        "shortcutRules": [],
                                                        "capsRules": [],
                                                    }));
                                                    this.rm_selected_profile_idx = next.len();
                                                    this.rm_add_profile_open = false;
                                                    prof_name_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    prof_proc_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.invoke_host_action_and_refresh(
                                                        "keyboardRemapper.updateSettings",
                                                        json!({ "appProfiles": next }),
                                                        format!("已创建应用专属映射配置：{proc_norm}"),
                                                        "keyboard_remapper",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    }),
            )
            // 2. 三大规则页签 + CapsLock 预设 + 真实规则明细与 6 类动作 CRUD 表单
            .child({
                let rules_now = active_rules.clone();
                let profs_now = app_profiles.clone();
                let tab_now = active_tab;
                let s_idx_now = scope_idx;

                let lbl_toggle = rm_label_inp.clone();
                let cparam_toggle = rm_cmd_param_inp.clone();
                let ppath_toggle = rm_prog_path_inp.clone();
                let pargs_toggle = rm_prog_args_inp.clone();
                let pdir_toggle = rm_prog_dir_inp.clone();

                let lbl_save = rm_label_inp.clone();
                let lbl_bcmd = rm_label_inp.clone();
                let cparam_save = rm_cmd_param_inp.clone();
                let ppath_save = rm_prog_path_inp.clone();
                let pargs_save = rm_prog_args_inp.clone();
                let pdir_save = rm_prog_dir_inp.clone();
                let ppath_test = rm_prog_path_inp.clone();
                let pargs_test = rm_prog_args_inp.clone();
                let pdir_test = rm_prog_dir_inp.clone();

                let tab_items: [(&'static str, String); 3] = [
                    ("key", format!("单键映射 ({})", scope_key_rules.len())),
                    ("shortcut", format!("快捷键映射 ({})", scope_sc_rules.len())),
                    ("caps", format!("CapsLock 超键层 ({})", scope_caps_rules.len())),
                ];

                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    // 页签切换条 + 新增规则按钮
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                segmented_track(pal).children(tab_items.iter().map(|(tid, tlbl)| {
                                    let next_tab = *tid;
                                    segmented_item(
                                        SharedString::from(format!("rm-tab-{tid}")),
                                        tlbl.clone(),
                                        active_tab == *tid,
                                        26.0,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.rm_active_tab = next_tab;
                                        this.rm_new_rule_open = false;
                                        this.rm_editing_rule_id = None;
                                        cx.notify();
                                    }))
                                })),
                            )
                            .child(
                                std_button(
                                    "rm-toggle-add",
                                    if self.rm_new_rule_open { "收起表单" } else { "新增映射规则" },
                                    BTN_H_COMPACT,
                                )
                                .when(!self.rm_new_rule_open, |b| b.primary())
                                .when(self.rm_new_rule_open, |b| b.outline())
                                .icon(t3k_btn_icon(if self.rm_new_rule_open { "x" } else { "plus" }))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.rm_new_rule_open = !this.rm_new_rule_open;
                                    this.rm_editing_rule_id = None;
                                    if this.rm_new_rule_open {
                                        this.rm_new_action_type = "key";
                                        this.rm_new_only_no_mod = false;
                                        this.rm_new_prog_hide = true;
                                        this.rm_new_prog_admin = false;
                                        this.rm_from_key_input.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.rm_to_val_input.update(cx, |s, cx| s.set_value("", window, cx));
                                        lbl_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        cparam_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        ppath_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        pargs_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                        pdir_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                    cx.notify();
                                })),
                            ),
                    )
                    // 全局 CapsLock 页签专属：3 套一键方向键预设
                    .when(active_tab == "caps" && scope_idx == 0, |col| {
                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .gap(px(6.0))
                                .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_muted).child("CapsLock 超键方向层一键预设"))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row())
                                        .gap(px(8.0))
                                        .children(presets.iter().map(|(pid, title, desc)| {
                                            let preset_id = *pid;
                                            let title_s = *title;
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .p(px(10.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(6.0))
                                                .justify_between()
                                                .child(
                                                    v_flex()
                                                        .min_w_0()
                                                        .gap(px(3.0))
                                                        .child(div().text_size(px(12.6)).font_weight(FontWeight::SEMIBOLD).child(*title))
                                                        .child(div().text_size(px(11.8)).font_weight(FontWeight::NORMAL).text_color(pal.text_muted).whitespace_normal().child(*desc)),
                                                )
                                                .child(
                                                    std_button(SharedString::from(format!("rm-pre-{pid}")), "套用此预设", BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.invoke_host_action_and_refresh(
                                                                "keyboardRemapper.applyPreset",
                                                                json!({ "presetId": preset_id }),
                                                                format!("已套用「{title_s}」方向键映射方案"),
                                                                "keyboard_remapper",
                                                                cx,
                                                            );
                                                        })),
                                                )
                                        })),
                                ),
                        )
                    })
                    // 完整新增 / 编辑规则表单（支持全部 6 种 targetType）
                    .when(self.rm_new_rule_open, |col| {
                        let is_edit = self.rm_editing_rule_id.is_some();
                        let cur_ttype = self.rm_new_action_type;
                        let target_types: &[(&'static str, &'static str)] = &[
                            ("key", "单键"),
                            ("combo", "组合键"),
                            ("builtin", "内置命令"),
                            ("program", "启动程序"),
                            ("text", "输入文本"),
                            ("disabled", "禁用屏蔽"),
                        ];
                        let quick_triggers: &[&'static str] = match active_tab {
                            "key" => &["CapsLock", "Esc", "Insert", "F1", "ScrollLock", "PrintScreen", "RAlt", "RCtrl"],
                            "shortcut" => &["Ctrl+Q", "Alt+W", "Ctrl+Shift+S", "Alt+Q", "Win+Alt+V"],
                            _ => &["I", "J", "K", "L", "H", "U", "O", "E", "S", "D", "F", "Space", "Backspace"],
                        };
                        let quick_target_keys: &[&'static str] = &[
                            "Up", "Down", "Left", "Right", "Home", "End", "Esc", "Backspace", "Delete", "Enter", "Tab", "PgUp", "PgDn", "VolumeMute",
                        ];
                        let quick_target_combos: &[&'static str] = &[
                            "Ctrl+C", "Ctrl+V", "Ctrl+W", "Ctrl+Z", "Alt+Left", "Alt+Right", "Win+Tab", "Ctrl+Shift+Esc",
                        ];
                        let rules_save = rules_now.clone();
                        let profs_save = profs_now.clone();

                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .p(px(12.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(10.0))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(div().text_size(px(13.2)).font_weight(FontWeight::SEMIBOLD).child(if is_edit {
                                            "编辑键盘映射规则"
                                        } else {
                                            "新增键盘映射规则"
                                        }))
                                        .child(
                                            std_button("rm-form-cancel", "取消", BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.rm_new_rule_open = false;
                                                    this.rm_editing_rule_id = None;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                // 触发键输入 + 常用快速触发键芯片
                                .child(
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child(match active_tab {
                                            "key" => "源触发单键（例如 CapsLock / Insert / RAlt）",
                                            "shortcut" => "源触发组合键（例如 Ctrl+Q / Alt+W / Ctrl+Shift+S）",
                                            _ => "按住 CapsLock 后按下的触发键（例如 I / J / K / L / Space）",
                                        }))
                                        .child(Input::new(&self.rm_from_key_input).cleanable(true))
                                        .child(
                                            h_flex()
                                                .gap(px(5.0))
                                                .flex_wrap()
                                                .children(quick_triggers.iter().enumerate().map(|(qi, k)| {
                                                    let k_str = *k;
                                                    std_button(SharedString::from(format!("rm-qtrig-{qi}")), *k, BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.rm_from_key_input.update(cx, |s, cx| s.set_value(k_str, window, cx));
                                                            cx.notify();
                                                        }))
                                                })),
                                        ),
                                )
                                // 单键页签专属：仅无修饰键时触发
                                .when(active_tab == "key", |box_col| {
                                    box_col.child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                Switch::new("rm-only-no-mod")
                                                    .checked(self.rm_new_only_no_mod)
                                                    .on_change(cx.listener(|this, v, _, cx| {
                                                        this.rm_new_only_no_mod = *v;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child("仅单独按下时触发（同时按住 Ctrl/Alt/Shift/Win 时放行原键）")),
                                    )
                                })
                                // 6 种目标动作类型切换
                                .child(
                                    segmented_track(pal)
                                        .flex_wrap()
                                        .children(target_types.iter().map(|(at, lbl)| {
                                            let next_at = *at;
                                            segmented_item(
                                                SharedString::from(format!("rm-at-{at}")),
                                                *lbl,
                                                cur_ttype == *at,
                                                24.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.rm_new_action_type = next_at;
                                                cx.notify();
                                            }))
                                        })),
                                )
                                // 6 类目标参数输入区
                                .child(match cur_ttype {
                                    "key" => v_flex()
                                        .gap(px(6.0))
                                        .child(Input::new(&self.rm_to_val_input).cleanable(true))
                                        .child(
                                            h_flex()
                                                .gap(px(5.0))
                                                .flex_wrap()
                                                .children(quick_target_keys.iter().enumerate().map(|(ki, k)| {
                                                    let k_str = *k;
                                                    std_button(SharedString::from(format!("rm-qtk-{ki}")), *k, BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.rm_to_val_input.update(cx, |s, cx| s.set_value(k_str, window, cx));
                                                            cx.notify();
                                                        }))
                                                })),
                                        )
                                        .into_any_element(),
                                    "combo" => v_flex()
                                        .gap(px(6.0))
                                        .child(Input::new(&self.rm_to_val_input).cleanable(true))
                                        .child(
                                            h_flex()
                                                .gap(px(5.0))
                                                .flex_wrap()
                                                .children(quick_target_combos.iter().enumerate().map(|(ki, k)| {
                                                    let k_str = *k;
                                                    std_button(SharedString::from(format!("rm-qtc-{ki}")), *k, BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.rm_to_val_input.update(cx, |s, cx| s.set_value(k_str, window, cx));
                                                            cx.notify();
                                                        }))
                                                })),
                                        )
                                        .into_any_element(),
                                    "builtin" => {
                                        let cur_bid = self.rm_to_val_input.read(cx).value().trim().parse::<i64>().unwrap_or(-1);
                                        v_flex()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .when(is_narrow, |d| d.flex_col())
                                                    .when(!is_narrow, |d| d.flex_row())
                                                    .gap(px(8.0))
                                                    .child(div().flex_1().child(Input::new(&self.rm_to_val_input).cleanable(true)))
                                                    .child(div().flex_1().child(Input::new(&rm_cmd_param_inp).cleanable(true))),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .children(QUICK_BUILTIN_COMMANDS.iter().map(|(cid, clbl)| {
                                                        let id_v = *cid;
                                                        let lbl_v = *clbl;
                                                        let lin = lbl_bcmd.clone();
                                                        selectable_chip(
                                                            SharedString::from(format!("rm-qbcmd-{cid}")),
                                                            format!("#{cid} {clbl}"),
                                                            cur_bid == *cid,
                                                            pal,
                                                        )
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.rm_to_val_input.update(cx, |s, cx| s.set_value(id_v.to_string(), window, cx));
                                                            if lin.read(cx).value().trim().is_empty() {
                                                                lin.update(cx, |s, cx| s.set_value(lbl_v, window, cx));
                                                            }
                                                            cx.notify();
                                                        }))
                                                    })),
                                            )
                                            .into_any_element()
                                    }
                                    "program" => v_flex()
                                        .gap(px(8.0))
                                        .child(
                                            h_flex()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(div().flex_1().child(Input::new(&rm_prog_path_inp).cleanable(true)))
                                                .child(
                                                    std_button("rm-prog-browse", "浏览...", BTN_H_STANDARD)
                                                        .outline()
                                                        .icon(t3k_btn_icon("folder-open"))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if !is_ipc_connected() {
                                                                this.toast_text = Some(("请从主程序启动以浏览选择可执行程序".into(), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let q = this.pending_action_results.clone();
                                                            let dirty = this.async_dirty.clone();
                                                            call_rpc("settings", "keyboardRemapper.browseProgram", json!({}), move |v| {
                                                                if let Ok(mut g) = q.lock() {
                                                                    g.push(("rm_browse_program".to_string(), v));
                                                                }
                                                                dirty.store(true, Ordering::Release);
                                                            });
                                                            this.notify_async_dirty();
                                                        })),
                                                )
                                                .child(
                                                    std_button("rm-prog-test", "测试启动", BTN_H_STANDARD)
                                                        .outline()
                                                        .icon(t3k_btn_icon("play"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let path = ppath_test.read(cx).value().trim().to_string();
                                                            if path.is_empty() {
                                                                this.toast_text = Some(("请先填写或浏览选择要启动的程序路径".into(), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let args = pargs_test.read(cx).value().trim().to_string();
                                                            let workdir = pdir_test.read(cx).value().trim().to_string();
                                                            this.invoke_host_action(
                                                                "keyboardRemapper.testLaunchProgram",
                                                                json!({
                                                                    "program": {
                                                                        "path": path,
                                                                        "args": args,
                                                                        "workingDir": workdir,
                                                                        "hideWindow": this.rm_new_prog_hide,
                                                                        "runAsAdmin": this.rm_new_prog_admin,
                                                                    }
                                                                }),
                                                                "测试启动程序成功".into(),
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row())
                                                .gap(px(8.0))
                                                .child(div().flex_1().child(Input::new(&rm_prog_args_inp).cleanable(true)))
                                                .child(div().flex_1().child(Input::new(&rm_prog_dir_inp).cleanable(true))),
                                        )
                                        .child(
                                            h_flex()
                                                .gap(px(14.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(
                                                    h_flex()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(
                                                            Switch::new("rm-prog-hide")
                                                                .checked(self.rm_new_prog_hide)
                                                                .on_change(cx.listener(|this, v, _, cx| {
                                                                    this.rm_new_prog_hide = *v;
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child("静默隐藏控制台窗口 (hideWindow)")),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(
                                                            Switch::new("rm-prog-admin")
                                                                .checked(self.rm_new_prog_admin)
                                                                .on_change(cx.listener(|this, v, _, cx| {
                                                                    this.rm_new_prog_admin = *v;
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child("以管理员权限运行 (runAsAdmin)")),
                                                ),
                                        )
                                        .into_any_element(),
                                    "text" => v_flex()
                                        .gap(px(5.0))
                                        .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child("触发时自动模拟键入的固定文本："))
                                        .child(Input::new(&self.rm_to_val_input).cleanable(true))
                                        .into_any_element(),
                                    _ => div()
                                        .px(px(10.0))
                                        .py(px(8.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.control_track)
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child("禁用屏蔽模式：触发该按键/快捷键时将直接吞没拦截，不向系统传递任何按键事件。")
                                        .into_any_element(),
                                })
                                // 备注 + 保存按钮
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(div().flex_1().child(Input::new(&rm_label_inp).cleanable(true)))
                                        .child(
                                            std_button("rm-save-new", if is_edit { "保存修改" } else { "添加规则" }, BTN_H_STANDARD)
                                                .primary()
                                                .icon(t3k_btn_icon("check"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let trigger = this.rm_from_key_input.read(cx).value().trim().to_string();
                                                    if trigger.is_empty() {
                                                        this.toast_text = Some(("请填写或点选源触发键后再保存".into(), true));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let ttype = this.rm_new_action_type;
                                                    let raw_label = lbl_save.read(cx).value().trim().to_string();
                                                    let mut rule_obj = match ttype {
                                                        "disabled" => {
                                                            let lbl = if raw_label.is_empty() { "屏蔽按键".to_string() } else { raw_label };
                                                            json!({
                                                                "trigger": trigger,
                                                                "targetType": "disabled",
                                                                "targetValue": "",
                                                                "label": lbl,
                                                                "enabled": true,
                                                            })
                                                        }
                                                        "program" => {
                                                            let ppath = ppath_save.read(cx).value().trim().to_string();
                                                            if ppath.is_empty() {
                                                                this.toast_text = Some(("请填写或浏览选择要启动的程序路径".into(), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let pargs = pargs_save.read(cx).value().trim().to_string();
                                                            let pdir = pdir_save.read(cx).value().trim().to_string();
                                                            let lbl = if raw_label.is_empty() { ppath.clone() } else { raw_label };
                                                            json!({
                                                                "trigger": trigger,
                                                                "targetType": "program",
                                                                "targetValue": ppath,
                                                                "program": {
                                                                    "path": ppath,
                                                                    "args": pargs,
                                                                    "workingDir": pdir,
                                                                    "hideWindow": this.rm_new_prog_hide,
                                                                    "runAsAdmin": this.rm_new_prog_admin,
                                                                },
                                                                "label": lbl,
                                                                "enabled": true,
                                                            })
                                                        }
                                                        "builtin" => {
                                                            let raw_val = this.rm_to_val_input.read(cx).value().trim().to_string();
                                                            let Ok(b_idx) = raw_val.parse::<i64>() else {
                                                                this.toast_text = Some(("请选择或输入有效的内置命令编号（0-56）".into(), true));
                                                                cx.notify();
                                                                return;
                                                            };
                                                            if !(0..=56).contains(&b_idx) {
                                                                this.toast_text = Some(("内置命令编号必须在 0-56 之间".into(), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let cparam = cparam_save.read(cx).value().trim().to_string();
                                                            let lbl = if raw_label.is_empty() {
                                                                builtin_command_label(b_idx).to_string()
                                                            } else {
                                                                raw_label
                                                            };
                                                            let mut obj = json!({
                                                                "trigger": trigger,
                                                                "targetType": "builtin",
                                                                "targetValue": b_idx.to_string(),
                                                                "label": lbl,
                                                                "enabled": true,
                                                            });
                                                            if !cparam.is_empty() {
                                                                if let Some(m) = obj.as_object_mut() {
                                                                    m.insert("commandParam".into(), json!(cparam));
                                                                }
                                                            }
                                                            obj
                                                        }
                                                        _ => {
                                                            let target_val = this.rm_to_val_input.read(cx).value().trim().to_string();
                                                            if target_val.is_empty() {
                                                                this.toast_text = Some(("请填写目标按键、组合键或输出文本内容".into(), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let lbl = if raw_label.is_empty() { target_val.clone() } else { raw_label };
                                                            json!({
                                                                "trigger": trigger,
                                                                "targetType": ttype,
                                                                "targetValue": target_val,
                                                                "label": lbl,
                                                                "enabled": true,
                                                            })
                                                        }
                                                    };

                                                    if tab_now == "key" && this.rm_new_only_no_mod {
                                                        if let Some(m) = rule_obj.as_object_mut() {
                                                            m.insert("onlyWithoutModifiers".into(), json!(true));
                                                        }
                                                    }

                                                    let mut next_rules = rules_save.clone();
                                                    let editing_id = this.rm_editing_rule_id.take();
                                                    let final_id = editing_id
                                                        .clone()
                                                        .unwrap_or_else(|| format!("{tab_now}-custom-{}", next_rules.len() + 1));
                                                    if let Some(m) = rule_obj.as_object_mut() {
                                                        m.insert("id".into(), json!(final_id));
                                                    }

                                                    if let Some(eid) = editing_id {
                                                        if let Some(pos) = next_rules.iter().position(|r| r.get("id").and_then(Value::as_str) == Some(eid.as_str())) {
                                                            let keep_en = next_rules[pos].get("enabled").and_then(Value::as_bool).unwrap_or(true);
                                                            if let Some(m) = rule_obj.as_object_mut() {
                                                                m.insert("enabled".into(), json!(keep_en));
                                                            }
                                                            next_rules[pos] = rule_obj;
                                                        } else {
                                                            next_rules.push(rule_obj);
                                                        }
                                                    } else {
                                                        next_rules.push(rule_obj);
                                                    }

                                                    this.rm_from_key_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.rm_to_val_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                    lbl_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    cparam_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    ppath_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    pargs_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    pdir_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                    this.rm_new_rule_open = false;

                                                    let patch = build_remap_rules_patch(s_idx_now, tab_now, next_rules, &profs_save);
                                                    this.invoke_host_action_and_refresh(
                                                        "keyboardRemapper.updateSettings",
                                                        patch,
                                                        "已保存键盘映射规则",
                                                        "keyboard_remapper",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    // 真实规则列表（准确读取 trigger / targetType / targetValue / program / enabled，0 个 Caps+? -> ?）
                    .child(if active_rules.is_empty() {
                        div()
                            .py(px(12.0))
                            .text_size(px(12.2))
                            .text_color(pal.text_muted)
                            .child(match active_tab {
                                "key" => "当前作用域暂无单键映射规则；点击右上角「新增映射规则」即可创建（如 Insert -> Delete）",
                                "shortcut" => "当前作用域暂无快捷键映射规则；点击右上角「新增映射规则」即可创建",
                                _ => "当前作用域暂无 CapsLock 超键规则；可套用上方预设或点击「新增映射规则」自由定制",
                            })
                            .into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(active_rules.iter().enumerate().map(|(i, rule)| {
                                let rid = rule
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let trig = rule
                                    .get("trigger")
                                    .or_else(|| rule.get("key"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let ttype = rule
                                    .get("targetType")
                                    .and_then(Value::as_str)
                                    .unwrap_or("key")
                                    .to_string();
                                let ttype_static: &'static str = match ttype.as_str() {
                                    "combo" => "combo",
                                    "builtin" | "command" => "builtin",
                                    "program" => "program",
                                    "text" => "text",
                                    "disabled" => "disabled",
                                    _ => "key",
                                };
                                let tval_raw = rule
                                    .get("targetValue")
                                    .map(|v| {
                                        v.as_str()
                                            .map(String::from)
                                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                                            .unwrap_or_default()
                                    })
                                    .unwrap_or_default();
                                let cparam = rule
                                    .get("commandParam")
                                    .or_else(|| rule.get("builtinParam"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let prog_path = rule
                                    .pointer("/program/path")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(tval_raw.as_str())
                                    .to_string();
                                let prog_args = rule.pointer("/program/args").and_then(Value::as_str).unwrap_or("").to_string();
                                let prog_dir = rule.pointer("/program/workingDir").and_then(Value::as_str).unwrap_or("").to_string();
                                let prog_hide = rule.pointer("/program/hideWindow").and_then(Value::as_bool).unwrap_or(true);
                                let prog_admin = rule.pointer("/program/runAsAdmin").and_then(Value::as_bool).unwrap_or(false);
                                let only_no_mod = rule.get("onlyWithoutModifiers").and_then(Value::as_bool).unwrap_or(false);
                                let label = rule.get("label").and_then(Value::as_str).unwrap_or("").trim().to_string();
                                let enabled = rule.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                                let target_summary = format_remap_target_summary(rule);
                                let show_label = !label.is_empty()
                                    && !label.eq_ignore_ascii_case(&tval_raw)
                                    && !label.eq_ignore_ascii_case(&target_summary);

                                let rules_sw = active_rules.clone();
                                let profs_sw = app_profiles.clone();
                                let rules_del = active_rules.clone();
                                let profs_del = app_profiles.clone();

                                let lbl_ed = rm_label_inp.clone();
                                let cparam_ed = rm_cmd_param_inp.clone();
                                let ppath_ed = rm_prog_path_inp.clone();
                                let pargs_ed = rm_prog_args_inp.clone();
                                let pdir_ed = rm_prog_dir_inp.clone();
                                let trig_ed = trig.clone();
                                let tval_ed = tval_raw.clone();
                                let label_ed = label.clone();

                                div()
                                    .w_full()
                                    .px(px(6.0))
                                    .py(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row().items_center().justify_between())
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(7.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(if active_tab == "caps" {
                                                kbd_cap(format!("Caps + {trig}"), pal)
                                            } else if active_tab == "shortcut" {
                                                kbd_combo(&trig, pal)
                                            } else {
                                                kbd_cap(trig, pal)
                                            })
                                            .when(active_tab == "key" && only_no_mod, |r| r.child(micro_tag("仅单按", false, pal)))
                                            .child(lucide_svg("chevron-right", 13.0).text_color(pal.text_muted))
                                            .child(micro_tag(remap_target_type_label(&ttype), true, pal))
                                            .child(if ttype == "key" || ttype == "combo" {
                                                kbd_combo(&target_summary, pal).into_any_element()
                                            } else {
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if enabled { pal.text_primary } else { pal.text_muted })
                                                    .child(target_summary)
                                                    .into_any_element()
                                            })
                                            .when(ttype == "program" && prog_hide, |r| r.child(micro_tag("无黑框", false, pal)))
                                            .when(ttype == "program" && prog_admin, |r| r.child(micro_tag("管理员", false, pal)))
                                            .when(show_label, |r| {
                                                r.child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child(format!("· {label}")))
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(5.0))
                                            .items_center()
                                            .flex_shrink_0()
                                            .child(
                                                Switch::new(SharedString::from(format!("rm-sw-{s_idx_now}-{tab_now}-{i}")))
                                                    .checked(enabled)
                                                    .on_change(cx.listener(move |this, next_en, _, cx| {
                                                        let mut next = rules_sw.clone();
                                                        if let Some(obj) = next.get_mut(i).and_then(Value::as_object_mut) {
                                                            obj.insert("enabled".into(), json!(*next_en));
                                                        }
                                                        let patch = build_remap_rules_patch(s_idx_now, tab_now, next, &profs_sw);
                                                        this.invoke_host_action_and_refresh(
                                                            "keyboardRemapper.updateSettings",
                                                            patch,
                                                            if *next_en { "已启用该映射规则" } else { "已停用该映射规则" },
                                                            "keyboard_remapper",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                icon_button(SharedString::from(format!("rm-ed-{s_idx_now}-{tab_now}-{i}")), "pencil", "编辑此规则", BTN_H_COMPACT)
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.rm_editing_rule_id = Some(if rid.is_empty() { format!("idx-{i}") } else { rid.clone() });
                                                        this.rm_new_rule_open = true;
                                                        this.rm_new_action_type = ttype_static;
                                                        this.rm_new_only_no_mod = only_no_mod;
                                                        this.rm_new_prog_hide = prog_hide;
                                                        this.rm_new_prog_admin = prog_admin;
                                                        this.rm_from_key_input.update(cx, |s, cx| s.set_value(trig_ed.clone(), window, cx));
                                                        this.rm_to_val_input.update(cx, |s, cx| s.set_value(tval_ed.clone(), window, cx));
                                                        lbl_ed.update(cx, |s, cx| s.set_value(label_ed.clone(), window, cx));
                                                        cparam_ed.update(cx, |s, cx| s.set_value(cparam.clone(), window, cx));
                                                        ppath_ed.update(cx, |s, cx| s.set_value(prog_path.clone(), window, cx));
                                                        pargs_ed.update(cx, |s, cx| s.set_value(prog_args.clone(), window, cx));
                                                        pdir_ed.update(cx, |s, cx| s.set_value(prog_dir.clone(), window, cx));
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                flat_trash_button(
                                                    SharedString::from(format!("rm-del-{s_idx_now}-{tab_now}-{i}")),
                                                    "删除规则",
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = rules_del.clone();
                                                    if i < next.len() {
                                                        next.remove(i);
                                                    }
                                                    let patch = build_remap_rules_patch(s_idx_now, tab_now, next, &profs_del);
                                                    this.invoke_host_action_and_refresh(
                                                        "keyboardRemapper.updateSettings",
                                                        patch,
                                                        "已删除该条映射规则",
                                                        "keyboard_remapper",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    })
            })
            // 3. 全局透传快捷键白名单 (passthroughShortcuts)
            .child({
                let pt_len = passthrough_shortcuts.len();
                let pt_add = passthrough_shortcuts.clone();
                let pt_quick = passthrough_shortcuts.clone();
                let pt_all = passthrough_shortcuts.clone();
                let pt_in_save = rm_pt_inp.clone();
                let quick_pts: &[&'static str] = &["F1", "Ctrl+Alt+A", "Alt+Q", "PrintScreen"];

                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(1.5))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("全局透传快捷键白名单 ({pt_len})")))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("白名单中的组合键将原样直通给系统或其他工具（如截图 F1 / QQ 截图 Ctrl+Alt+A），不被映射拦截")),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .children(quick_pts.iter().enumerate().map(|(qi, combo)| {
                                let c_str = *combo;
                                let list_q = pt_quick.clone();
                                let already = pt_quick.iter().any(|x| x.eq_ignore_ascii_case(combo));
                                selectable_chip(
                                    SharedString::from(format!("rm-pt-q-{qi}")),
                                    format!("+ {combo}"),
                                    already,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = list_q.clone();
                                    if !next.iter().any(|x| x.eq_ignore_ascii_case(c_str)) {
                                        next.push(c_str.to_string());
                                    }
                                    this.invoke_host_action_and_refresh(
                                        "keyboardRemapper.updateSettings",
                                        json!({ "passthroughShortcuts": next }),
                                        format!("已将 {c_str} 加入透传白名单"),
                                        "keyboard_remapper",
                                        cx,
                                    );
                                }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(div().flex_1().child(Input::new(&rm_pt_inp).cleanable(true)))
                            .child(
                                std_button("rm-add-pt", "添加透传", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let combo = pt_in_save.read(cx).value().trim().to_string();
                                        if combo.is_empty() {
                                            this.toast_text = Some(("请输入要加入透传白名单的快捷键（如 F1 / Ctrl+Alt+A）".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        let mut next = pt_add.clone();
                                        if !next.iter().any(|x| x.eq_ignore_ascii_case(&combo)) {
                                            next.push(combo);
                                        }
                                        pt_in_save.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.invoke_host_action_and_refresh(
                                            "keyboardRemapper.updateSettings",
                                            json!({ "passthroughShortcuts": next }),
                                            "已更新全局透传快捷键白名单",
                                            "keyboard_remapper",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .when(pt_len > 0, |col| {
                        col.child(
                            v_flex()
                                .child(flat_divider(pal))
                                .children(passthrough_shortcuts.into_iter().enumerate().map(|(i, combo)| {
                                    let c_rm = combo.clone();
                                    let list_now = pt_all.clone();
                                    h_flex()
                                        .h(px(34.0))
                                        .px(px(6.0))
                                        .rounded(px(R_CONTROL))
                                        .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                        .hover(move |s| s.bg(pal.wash))
                                        .items_center()
                                        .justify_between()
                                        .child(kbd_combo(&combo, pal))
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("rm-pt-del-{i}")),
                                                "移除透传快捷键",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = list_now.clone();
                                                next.retain(|x| !x.eq_ignore_ascii_case(&c_rm));
                                                this.invoke_host_action_and_refresh(
                                                    "keyboardRemapper.updateSettings",
                                                    json!({ "passthroughShortcuts": next }),
                                                    "已移除该透传快捷键",
                                                    "keyboard_remapper",
                                                    cx,
                                                );
                                            })),
                                        )
                                })),
                        )
                    })
            })
            // 4. 排除应用名单（支持一键从运行中窗口添加 + 空输入 Toast）
            .child({
                let excl_len = excluded_apps.len();
                let has_excl = excl_len > 0;
                let excl_add = excluded_apps.clone();
                let excl_quick = excluded_apps.clone();
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("键盘映射排除应用名单 ({excl_len})")))
                    .when(!running_procs.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .gap(px(5.0))
                                .child(div().text_size(px(11.8)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child("点击下方运行中进程一键加入排除名单："))
                                .child(
                                    h_flex()
                                        .gap(px(5.0))
                                        .flex_wrap()
                                        .children(running_procs.iter().enumerate().map(|(wi, (proc_n, _))| {
                                            let already = excl_quick.iter().any(|x| x.eq_ignore_ascii_case(proc_n));
                                            let p_val = proc_n.clone();
                                            let list_q = excl_quick.clone();
                                            selectable_chip(
                                                SharedString::from(format!("rm-excl-pick-{wi}")),
                                                proc_n.clone(),
                                                already,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = list_q.clone();
                                                if !next.iter().any(|x| x.eq_ignore_ascii_case(&p_val)) {
                                                    next.push(p_val.clone());
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "keyboardRemapper.updateSettings",
                                                    json!({ "excludedApps": next }),
                                                    format!("已将 {p_val} 加入键盘映射排除名单"),
                                                    "keyboard_remapper",
                                                    cx,
                                                );
                                            }))
                                        })),
                                ),
                        )
                    })
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(div().flex_1().child(Input::new(&self.rm_excl_input).cleanable(true)))
                            .child(
                                std_button("rm-add-excl", "添加排除", BTN_H_STANDARD)
                                    .outline()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let p = normalize_exe_name(&this.rm_excl_input.read(cx).value());
                                        if p.is_empty() {
                                            this.toast_text = Some(("请输入要排除的进程名（如 cs2.exe / mstsc.exe）".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        let mut next = excl_add.clone();
                                        if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                            next.push(p);
                                        }
                                        this.rm_excl_input.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.invoke_host_action_and_refresh(
                                            "keyboardRemapper.updateSettings",
                                            json!({ "excludedApps": next }),
                                            "已更新键盘映射排除应用名单",
                                            "keyboard_remapper",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .when(has_excl, |col| {
                        let all_excl = excluded_apps.clone();
                        col.child(
                            v_flex()
                                .child(flat_divider(pal))
                                .children(excluded_apps.into_iter().enumerate().map(|(i, app)| {
                                    let app_rm = app.clone();
                                    let list_now = all_excl.clone();
                                    h_flex()
                                        .h(px(34.0))
                                        .px(px(6.0))
                                        .rounded(px(R_CONTROL))
                                        .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                        .hover(move |s| s.bg(pal.wash))
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            h_flex()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(lucide_svg("shield", 13.5).text_color(pal.text_muted))
                                                .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(app)),
                                        )
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("rm-excl-del-{i}")),
                                                "移除排除应用",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = list_now.clone();
                                                next.retain(|x| !x.eq_ignore_ascii_case(&app_rm));
                                                this.invoke_host_action_and_refresh(
                                                    "keyboardRemapper.updateSettings",
                                                    json!({ "excludedApps": next }),
                                                    "已移除排除应用",
                                                    "keyboard_remapper",
                                                    cx,
                                                );
                                            })),
                                        )
                                })),
                        )
                    })
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 11. 全局快速搜索工作台 (search) — 服务监控 + 驱动器 + 排除目录 + CLI/MCP + 语法手册
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_search_workbench(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "service" => {
                let running = self.search_service_status.get("running").and_then(Value::as_bool).unwrap_or(false);
                let ws_bytes = self.search_service_status.get("workingSetBytes").and_then(Value::as_u64).unwrap_or(0);
                let mft_drives = self.search_service_status.get("mftDriveCount").and_then(Value::as_u64).unwrap_or(0);
                let run_mode = self.search_service_status.get("serviceRunMode").and_then(Value::as_str).unwrap_or("standby");

                let excluded_dirs: Vec<String> = self
                    .domains
                    .get("search")
                    .and_then(|v| {
                        v.get("customExcludedPaths")
                            .or_else(|| v.pointer("/uiPreferences/customExcludedPaths"))
                            .or_else(|| v.get("excludedPaths"))
                            .or_else(|| v.get("excludeDirs"))
                    })
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();

                v_flex()
                    .gap(px(14.0))
                    // 索引服务实时监控卡（严格 DEMAND_START，仅手动点击才唤醒）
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
                                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("全盘 NTFS MFT 索引服务监控"))
                                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("严格按需启动 (DEMAND_START)，未呼出秒搜前零后台内存驻留")),
                                    )
                                    .child(if running {
                                        pulsing_status_pill("srch-svc-dot", pal.success, "索引服务在线", pal)
                                    } else {
                                        status_pill(pal.text_muted, "按需待机（0 MB）", pal)
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("srch-btn-start", "启动服务", BTN_H_STANDARD)
                                            .primary()
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text = Some(("当前为独立预览模式，请通过 Tools3000.exe 主程序启动索引服务".into(), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                let q_toast = this.pending_toasts.clone();
                                                let q_act = this.pending_action_results.clone();
                                                let dirty = this.async_dirty.clone();
                                                // 严格遵循 DEMAND_START 生命周期契约：先通过用户显式动作标记 search.windowShown 再触发 search.warmup
                                                call_rpc("settings", "search.windowShown", json!({}), move |_| {
                                                    call_rpc("settings", "search.warmup", json!({}), move |val| {
                                                        let err_raw = val
                                                            .get("error")
                                                            .or_else(|| val.get("errorMessage"))
                                                            .and_then(Value::as_str)
                                                            .unwrap_or("");
                                                        let msg = if !err_raw.is_empty() {
                                                            (friendly_backend_error(err_raw), true)
                                                        } else {
                                                            ("已按需拉起全盘 NTFS 索引服务".to_string(), false)
                                                        };
                                                        if let Ok(mut g) = q_toast.lock() {
                                                            g.push(msg);
                                                        }
                                                        if let Ok(mut g) = q_act.lock() {
                                                            g.push(("_refresh_page:search".to_string(), val));
                                                        }
                                                        dirty.store(true, Ordering::Release);
                                                    });
                                                });
                                                this.notify_async_dirty();
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-stop", "停止服务", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("power"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.stopService",
                                                    json!({}),
                                                    "已停止索引服务并释放全部工作集内存",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-rebuild", "重建索引", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("refresh-cw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.rebuildIndex",
                                                    json!({}),
                                                    "已开始重新构建全盘文件索引",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-trim", "释放内存", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("memory-stick"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.trimMemory",
                                                    json!({}),
                                                    "已收缩索引服务物理工作集内存",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-open", "呼出秒搜", BTN_H_STANDARD)
                                            .ghost()
                                            .icon(t3k_btn_icon("search"))
                                            .on_click(|_, _, _| {
                                                push_host_command(HostUiCommand::ShowSearch { initial_query: None });
                                            }),
                                    ),
                            ),
                    )
                    // 3 枚独立扁平遥测卡
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .child(metric_tile("服务物理工作集", format_bytes_human(ws_bytes), None, running, pal))
                            .child(metric_tile("MFT 实时监听卷", format!("{mft_drives} 个分区"), None, false, pal))
                            .child(metric_tile("部署运行模式", run_mode.to_string(), None, false, pal)),
                    )
                    // 磁盘驱动器状态扁平列表（零盒中套盒）
                    .when(!self.search_drives.is_empty(), |col| {
                        col.child(
                            elevated_card(pal)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .px(px(16.0))
                                        .py(px(11.0))
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("本机磁盘驱动器 ({})", self.search_drives.len())),
                                )
                                .children(self.search_drives.iter().map(|d| {
                                    let path = d.get("path").and_then(Value::as_str).unwrap_or("C:\\");
                                    let fs = d.get("fileSystem").and_then(Value::as_str).unwrap_or("NTFS");
                                    let label = d.get("volumeLabel").and_then(Value::as_str).unwrap_or("");
                                    let total_b = d.get("totalBytes").and_then(Value::as_u64).unwrap_or(0);
                                    h_flex()
                                        .h(px(36.0))
                                        .px(px(16.0))
                                        .border_t_1()
                                        .border_color(pal.divider)
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            h_flex()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(lucide_svg("hard-drive", 14.0).text_color(pal.text_muted))
                                                .child(div().text_size(px(12.8)).font_weight(FontWeight::MEDIUM).child(if label.is_empty() { path.to_string() } else { format!("{path} ({label})") })),
                                        )
                                        .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(format!("{fs} · {}", format_bytes_human(total_b))))
                                })),
                        )
                    })
                    // 排除目录管理（扁平无套盒）
                    .child({
                        let dirs_len = excluded_dirs.len();
                        let has_dirs = dirs_len > 0;
                        let dirs_add = excluded_dirs.clone();
                        elevated_card(pal)
                            .p(px(16.0))
                            .gap(px(10.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("排除索引目录管理 ({dirs_len})")))
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(div().flex_1().child(Input::new(&self.search_excl_input).cleanable(true)))
                                    .child(
                                        std_button("srch-excl-browse", "浏览...", BTN_H_STANDARD)
                                            .outline()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text = Some(("请从主程序启动以浏览选择要排除索引的目录".into(), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                let q = this.pending_action_results.clone();
                                                let dirty = this.async_dirty.clone();
                                                call_rpc("settings", "search.browseExcludeDirectory", json!({}), move |v| {
                                                    if let Ok(mut g) = q.lock() {
                                                        g.push(("_search_browse_excl".to_string(), v));
                                                    }
                                                    dirty.store(true, Ordering::Release);
                                                });
                                                this.notify_async_dirty();
                                            })),
                                    )
                                    .child(
                                        std_button("srch-excl-add", "加入排除", BTN_H_STANDARD)
                                            .outline()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let p = this.search_excl_input.read(cx).value().trim().to_string();
                                                if p.is_empty() {
                                                    this.toast_text = Some(("请输入或浏览选择要排除索引的目录完整路径".into(), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                let mut next = dirs_add.clone();
                                                if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                                    next.push(p);
                                                }
                                                this.search_excl_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                this.invoke_host_action_and_refresh(
                                                    "search.saveSettings",
                                                    json!({ "customExcludedPaths": next }),
                                                    "已更新搜索排除目录",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .when(has_dirs, |col| {
                                let all_dirs = excluded_dirs.clone();
                                col.child(
                                    v_flex()
                                        .child(flat_divider(pal))
                                        .children(excluded_dirs.into_iter().enumerate().map(|(i, dir)| {
                                            let dir_rm = dir.clone();
                                            let list_now = all_dirs.clone();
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
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(lucide_svg("folder", 14.0).text_color(pal.text_muted))
                                                        .child(div().text_size(px(12.2)).font_weight(FontWeight::MEDIUM).truncate().child(dir)),
                                                )
                                                .child(
                                                    flat_trash_button(
                                                        SharedString::from(format!("srch-excl-del-{i}")),
                                                        "移除排除目录",
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = list_now.clone();
                                                        next.retain(|x| !x.eq_ignore_ascii_case(&dir_rm));
                                                        this.invoke_host_action_and_refresh(
                                                            "search.saveSettings",
                                                            json!({ "customExcludedPaths": next }),
                                                            "已移除搜索排除目录",
                                                            "search",
                                                            cx,
                                                        );
                                                    })),
                                                )
                                        })),
                                )
                            })
                    })
                    .into_any_element()
            }
            "integration" => {
                let ipc_active = self.search_service_status.pointer("/everythingIpc/active").and_then(Value::as_bool).unwrap_or(false);
                let cli_installed = self.search_cli_info.get("installed").and_then(Value::as_bool).unwrap_or(false);
                let cli_version = self.search_cli_info.get("version").and_then(Value::as_str).unwrap_or("");
                let exe_path = self
                    .search_cli_info
                    .get("executablePath")
                    .or_else(|| self.search_cli_info.get("cliPath"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("tools3000-cli.exe");
                let cli_cmd = format!("\"{exe_path}\" search \"report\" --limit 20");
                let mcp_cmd = self
                    .search_cli_info
                    .get("mcpConfig")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .unwrap_or_else(|| {
                        json!({ "command": exe_path, "args": ["mcp-server"] }).to_string()
                    });
                let cli_copy = cli_cmd.clone();
                let mcp_copy = mcp_cmd.clone();

                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("CLI / MCP AI 工具集成与 Everything IPC 协同"))
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(status_pill(
                                        if cli_installed { pal.success } else { pal.text_muted },
                                        if cli_installed {
                                            if cli_version.is_empty() {
                                                "CLI 已就绪".to_string()
                                            } else {
                                                format!("CLI v{cli_version}")
                                            }
                                        } else {
                                            "未检测到 CLI".to_string()
                                        },
                                        pal,
                                    ))
                                    .child(status_pill(
                                        if ipc_active { pal.success } else { pal.text_muted },
                                        if ipc_active { "Everything IPC 桥接活跃" } else { "Everything IPC 待机" },
                                        pal,
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.control_track)
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(12.0)).text_color(pal.text_secondary).child(cli_cmd))
                            .child(
                                std_button("srch-cp-cli", "复制 CLI", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("copy"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.copyText",
                                            json!({ "text": cli_copy }),
                                            "已复制 CLI 检索示例命令".into(),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.control_track)
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(12.0)).text_color(pal.text_secondary).child(mcp_cmd))
                            .child(
                                std_button("srch-cp-mcp", "复制 MCP", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("copy"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.copyText",
                                            json!({ "text": mcp_copy }),
                                            "已复制 MCP AI 接入配置".into(),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            "syntax" => {
                let syntax_rows: &[(&str, &str)] = &[
                    ("ext:pdf;docx", "按一个或多个文件扩展名精确过滤"),
                    ("size:>10mb", "按体积筛选（支持 kb / mb / gb 与 > < .. 区间）"),
                    ("dm:today / dm:thisweek", "按修改日期筛选（today / yesterday / thisweek / thismonth）"),
                    ("content:关键字", "穿透检索文档正文与源码内部文本"),
                    ("folder:项目", "仅匹配文件夹名称"),
                    ("regex:^IMG_\\d+", "使用正则表达式精准匹配文件名"),
                    ("jh / jihua", "自动支持中文拼音首字母与全拼极速匹配"),
                    ("= (1024*768)/2", "内置实时算术计算器、进制与单位换算"),
                ];
                elevated_card(pal)
                    .overflow_hidden()
                    .children(syntax_rows.iter().enumerate().map(|(i, (syn, desc))| {
                        h_flex()
                            .w_full()
                            .px(px(16.0))
                            .py(px(10.0))
                            .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                            .items_center()
                            .justify_between()
                            .gap(px(14.0))
                            .child(kbd_cap(*syn, pal))
                            .child(div().flex_1().text_right().text_size(px(12.2)).text_color(pal.text_muted).child(*desc))
                    }))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 12. 对话框助手工作台 (dialog_enhancer) — Arke 扁平桌面列表（零盒中套盒）
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_dialog_enhancer_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .gap(px(14.0))
            // 收藏目录管理：Arke 扁平桌面列表（1px 细线分隔，34px 行高，零嵌套灰盒，中性精巧按钮）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("对话框常用收藏目录 ({})", self.dialog_favorites.len())))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(div().flex_1().child(Input::new(&self.dlg_fav_path_input).cleanable(true)))
                            .child(
                                std_button("dlg-add-fav", "添加收藏目录", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let p = this.dlg_fav_path_input.read(cx).value().trim().to_string();
                                        if p.is_empty() {
                                            this.toast_text = Some(("请输入要收藏的文件夹完整路径（如 D:\\Projects）".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        this.dlg_fav_path_input.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.invoke_host_action_and_refresh(
                                            "dialog.addFavorite",
                                            json!({ "path": p }),
                                            "已添加到文件对话框收藏目录",
                                            "dialog_enhancer",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(if self.dialog_favorites.is_empty() {
                        div().text_size(px(12.0)).text_color(pal.text_muted).child("暂无自定义收藏目录；添加后将在所有打开/保存对话框边缘一键直达").into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(self.dialog_favorites.iter().enumerate().map(|(i, fav)| {
                                let path = fav
                                    .as_str()
                                    .or_else(|| fav.get("path").and_then(Value::as_str))
                                    .unwrap_or("")
                                    .to_string();
                                let p_rm = path.clone();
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
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(lucide_svg("folder", 14.0).text_color(pal.text_muted))
                                            .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(pal.text_primary).truncate().child(path)),
                                    )
                                    .child(
                                        flat_trash_button(
                                            SharedString::from(format!("dlg-rm-fav-{i}")),
                                            "移除收藏",
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "dialog.removeFavorite",
                                                json!({ "path": p_rm }),
                                                "已移除收藏目录",
                                                "dialog_enhancer",
                                                cx,
                                            );
                                        })),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            // 分应用路径记忆 + 黑名单（1px 扁平无嵌套行）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("分应用路径记忆 ({} 条)", self.dialog_app_memories.len())))
                            .when(!self.dialog_app_memories.is_empty(), |r| {
                                r.child(
                                    std_button("dlg-clr-mems", "清空全部记忆", BTN_H_COMPACT)
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "dialog.clearAppMemories",
                                                json!({}),
                                                "已清空分应用路径记忆",
                                                "dialog_enhancer",
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    )
                    .when(!self.dialog_app_memories.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .child(flat_divider(pal))
                                .children(self.dialog_app_memories.iter().enumerate().take(8).map(|(i, m)| {
                                    let app = m.get("processName").or_else(|| m.get("appName")).and_then(Value::as_str).unwrap_or("应用").to_string();
                                    let path = m.get("lastPath").or_else(|| m.get("path")).and_then(Value::as_str).unwrap_or("").to_string();
                                    let app_rm = app.clone();
                                    h_flex()
                                        .min_h(px(36.0))
                                        .px(px(6.0))
                                        .py(px(5.0))
                                        .rounded(px(R_CONTROL))
                                        .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                        .hover(move |s| s.bg(pal.wash))
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(1.5))
                                                .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).truncate().child(app))
                                                .child(div().text_size(px(11.8)).text_color(pal.text_muted).truncate().child(path)),
                                        )
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("dlg-rm-m-{i}")),
                                                "删除记忆",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "dialog.removeAppMemory",
                                                    json!({ "processName": app_rm }),
                                                    "已清除该应用路径记忆",
                                                    "dialog_enhancer",
                                                    cx,
                                                );
                                            })),
                                        )
                                })),
                        )
                    })
                    .child(flat_divider(pal))
                    .child(
                        v_flex()
                            .gap(px(8.0))
                            .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(format!("排除黑名单进程 ({})", self.dialog_blacklist.len())))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .child(div().flex_1().child(Input::new(&self.dlg_blacklist_input).cleanable(true)))
                                    .child(
                                        std_button("dlg-add-blk", "加入黑名单", BTN_H_STANDARD)
                                            .outline()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let p = this.dlg_blacklist_input.read(cx).value().trim().to_string();
                                                if p.is_empty() {
                                                    this.toast_text = Some(("请输入要加入对话框助手黑名单的进程名（如 notepad.exe）".into(), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                if !this.dialog_blacklist.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                                    this.dialog_blacklist.push(p);
                                                }
                                                let next = this.dialog_blacklist.clone();
                                                this.dlg_blacklist_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                this.invoke_host_action_and_refresh(
                                                    "dialog.setBlacklist",
                                                    json!({ "blacklist": next }),
                                                    "已更新对话框助手排除黑名单",
                                                    "dialog_enhancer",
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .when(!self.dialog_blacklist.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .child(flat_divider(pal))
                                        .children(self.dialog_blacklist.iter().enumerate().map(|(i, proc_name)| {
                                            let p_rm = proc_name.clone();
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
                                                        .child(lucide_svg("shield", 14.0).text_color(pal.text_muted))
                                                        .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(proc_name.clone())),
                                                )
                                                .child(
                                                    flat_trash_button(
                                                        SharedString::from(format!("dlg-rm-blk-{i}")),
                                                        "移出黑名单",
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.dialog_blacklist.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                                        let next = this.dialog_blacklist.clone();
                                                        this.invoke_host_action_and_refresh(
                                                            "dialog.setBlacklist",
                                                            json!({ "blacklist": next }),
                                                            "已从黑名单移除该进程",
                                                            "dialog_enhancer",
                                                            cx,
                                                        );
                                                    })),
                                                )
                                        })),
                                )
                            }),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 13. 文件占用解锁工作台 (file_locksmith)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_file_locksmith_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("快速检测并解除文件占用锁定"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("遇到无法删除、移动或重命名的文件时，一键定位并安全释放占用进程句柄")),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                std_button("fl-pick-file", "选择文件检测", BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("file"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some(("请从主程序启动以调用文件占用检测器".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        let q = this.pending_action_results.clone();
                                        let dirty = this.async_dirty.clone();
                                        call_rpc("settings", "system.browseFileLocksmithTarget", json!({ "folder": false }), move |v| {
                                            if let Ok(mut g) = q.lock() {
                                                g.push(("_file_locksmith_browse".to_string(), v));
                                            }
                                            dirty.store(true, Ordering::Release);
                                        });
                                        this.notify_async_dirty();
                                    })),
                            )
                            .child(
                                std_button("fl-pick-folder", "选择文件夹检测", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("folder-open"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some(("请从主程序启动以调用目录占用检测器".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        let q = this.pending_action_results.clone();
                                        let dirty = this.async_dirty.clone();
                                        call_rpc("settings", "system.browseFileLocksmithTarget", json!({ "folder": true }), move |v| {
                                            if let Ok(mut g) = q.lock() {
                                                g.push(("_file_locksmith_browse".to_string(), v));
                                            }
                                            dirty.store(true, Ordering::Release);
                                        });
                                        this.notify_async_dirty();
                                    })),
                            ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 14. Picasa 看图器工作台 (picasa_viewer) — 41 格式扁平矩阵 + 快捷键速查
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_picasa_viewer_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let installed = self.domains.get("picasa").and_then(|v| v.get("installed")).and_then(Value::as_bool).unwrap_or(true);
        let reg_cnt = self.domains.get("picasa").and_then(|v| v.get("registeredCount")).and_then(Value::as_u64).unwrap_or(0);

        v_flex()
            .gap(px(14.0))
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
                                    .gap(px(2.5))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("Picasa 极速看图器 & 41 格式关联"))
                                            .child(status_pill(
                                                if installed { pal.success } else { pal.warning },
                                                if installed { format!("已就绪 · 已关联 {reg_cnt}/41 格式") } else { "未找到组件".into() },
                                                pal,
                                            )),
                                    )
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("毫秒级无边框悬浮看图，原生解码常见位图、现代高压缩及专业相机 RAW/HDR")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("pic-launch", "测试打开看图器", BTN_H_STANDARD)
                                            .primary()
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action("picasaViewer.launchViewer", json!({}), "已拉起 Picasa 看图器".into(), cx);
                                            })),
                                    )
                                    .child(
                                        std_button("pic-assoc-all", "关联全部 41 格式", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "picasaViewer.associateAll",
                                                    json!({}),
                                                    "已完成全部 41 种图片格式关联",
                                                    "picasa_viewer",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("pic-unassoc-all", "取消全部关联", BTN_H_STANDARD)
                                            .outline()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "picasaViewer.unassociateAll",
                                                    json!({}),
                                                    "已取消 Picasa 图片格式关联",
                                                    "picasa_viewer",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("pic-def-apps", "系统默认应用", BTN_H_STANDARD)
                                            .ghost()
                                            .icon(t3k_btn_icon("external-link"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action("picasaViewer.openDefaultApps", json!({}), "已打开 Windows 默认应用设置".into(), cx);
                                            })),
                                    ),
                            ),
                    )
                    // 41 种格式扁平分类行（1px 细线分隔，彻底去除双层盒中套盒）
                    .child(
                        v_flex()
                            .children(PICASA_FORMAT_GROUPS.iter().map(|(grp, exts)| {
                                v_flex()
                                    .py(px(9.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .gap(px(6.0))
                                    .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_muted).child(*grp))
                                    .child(
                                        h_flex()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .children(exts.iter().map(|ext| {
                                                div()
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(*ext)
                                            })),
                                    )
                            })),
                    ),
            )
            // 看图快捷键速查卡
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(8.0))
                    .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child("看图器常用操作快捷键"))
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .flex_wrap()
                            .children([
                                ("滚轮", "无级缩放"),
                                ("左/右方向键", "切换同目录图片"),
                                ("Enter", "切换独立窗/悬浮态"),
                                ("1 / 0", "100% 原始 / 适配窗口"),
                                ("R / L", "顺/逆时针旋转 90°"),
                                ("Esc / 点击空白", "极速退出"),
                            ].into_iter().map(|(k, desc)| {
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(kbd_cap(k, pal))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(desc))
                            })),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 15. 按键回显工作台 (keycast) — 纯中性 6 方位停靠沙盘 + 机械键帽预览
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_keycast_stage(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let top_row: &[(&str, &str)] = &[
            ("top_left", "左上"),
            ("top_center", "正上"),
            ("top_right", "右上"),
        ];
        let bottom_row: &[(&str, &str)] = &[
            ("bottom_left", "左下"),
            ("bottom_center", "正下（推荐）"),
            ("bottom_right", "右下"),
        ];

        let render_spot = |pid: &'static str, label: &'static str, align_idx: usize, cx: &mut Context<Self>| {
            let active = self.keycast_position == pid;
            let pill = selectable_chip(
                SharedString::from(format!("kc-pos-{pid}")),
                label,
                active,
                pal,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.keycast_position = pid.to_string();
                let dom = this.domains.entry("keycast".to_string()).or_insert_with(|| json!({}));
                write_dotted_value(dom, "position", json!(pid));
                this.invoke_host_action(
                    "keycast.updateSettings",
                    json!({ "position": pid }),
                    format!("已将按键回显停靠位置设为：{label}"),
                    cx,
                );
                cx.notify();
            }));

            let slot = h_flex().flex_1().items_center();
            match align_idx {
                0 => slot.justify_start().child(pill),
                1 => slot.justify_center().child(pill),
                _ => slot.justify_end().child(pill),
            }
        };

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
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("屏幕 6 方位停靠实时沙盘"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("点击下方显示器落点即时写回停靠坐标，并可直接触发实体屏幕演示")),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                std_button("kc-trigger-demo", "立即屏幕演示", BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("play"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "keycast.trigger",
                                            json!({}),
                                            "已在屏幕触发实体按键回显 HUD 演示".into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("kc-reset-def", "恢复默认", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "keycast.resetDefaults",
                                            json!({}),
                                            "已恢复按键回显出厂默认样式",
                                            "keycast",
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .items_center()
                    .child(
                        div()
                            .p(px(7.0))
                            .rounded(px(10.0))
                            .bg(if pal.dark { rgb(0x0B0B0D) } else { rgb(0x27272A) })
                            .border_1()
                            .border_color(hsla(0.0, 0.0, 1.0, 0.10))
                            .child(
                                v_flex()
                                    .w(px(if is_narrow { 420.0 } else { 520.0 }))
                                    .h(px(204.0))
                                    .p(px(14.0))
                                    .justify_between()
                                    .rounded(px(6.0))
                                    .bg(if pal.dark { rgb(0x141518) } else { rgb(0xEFEFF1) })
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap(px(8.0))
                                            .children(top_row.iter().enumerate().map(|(i, (pid, lbl))| render_spot(pid, lbl, i, cx))),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .justify_center()
                                            .items_center()
                                            .child(
                                                h_flex()
                                                    .px(px(14.0))
                                                    .py(px(8.0))
                                                    .rounded(px(R_CARD))
                                                    .bg(rgb(0x18191B))
                                                    .border_1()
                                                    .border_color(hsla(0.0, 0.0, 1.0, 0.14))
                                                    .shadow(floating_shadows(true))
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(kbd_combo("Ctrl+Shift+S", GpuiPalette::from_tokens(true, &self.accent))),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap(px(8.0))
                                            .children(bottom_row.iter().enumerate().map(|(i, (pid, lbl))| render_spot(pid, lbl, i, cx))),
                                    ),
                            ),
                    )
                    .child(div().w(px(48.0)).h(px(8.0)).bg(if pal.dark { rgb(0x27272A) } else { rgb(0x52525B) }))
                    .child(div().w(px(100.0)).h(px(4.0)).rounded(px(99.0)).bg(if pal.dark { rgb(0x3F3F46) } else { rgb(0x71717A) })),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 16. 聚光灯与鼠标特效工作台 (spotlight)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_spotlight_workbench(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("聚光灯、电影平滑放大与鼠标流光演示"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("局部微视口硬件渲染，完美避让 Windows 专注助手；下方全部 10 种水波纹与 9 种轨迹完整可选")),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                std_button("spot-try-now", "立即体验聚光灯", BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("sparkles"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "spotlight.trigger",
                                            json!({}),
                                            "已点亮屏幕聚光灯演示（按 Esc 或单击退出）".into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("spot-dismiss", "关闭演示", BTN_H_STANDARD)
                                    .outline()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "spotlight.dismiss",
                                            json!({}),
                                            "已关闭当前聚光灯特效".into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("spot-reset", "恢复默认", BTN_H_STANDARD)
                                    .ghost()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "spotlight.resetDefaults",
                                            json!({}),
                                            "已恢复聚光灯与鼠标特效默认配置",
                                            "spotlight",
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 17. 远程控制增强工作台 (remote_boost) — 前台感知 + 急救冲刷 + 扁平进程名单
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_remote_boost_workbench(
        &self,
        pal: GpuiPalette,
        _is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_rem = self.remote_state.get("isRemoteForeground").and_then(Value::as_bool).unwrap_or(false);
        let active_proc = self.remote_state.get("activeProcess").and_then(Value::as_str).unwrap_or("");
        let ime_clean = self.remote_state.get("imeSanitized").and_then(Value::as_bool).unwrap_or(false);

        let procs: Vec<String> = self
            .domains
            .get("remote")
            .and_then(|v| v.get("targetProcesses"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_else(|| {
                vec![
                    "mstsc.exe".into(),
                    "ToDesk.exe".into(),
                    "SunloginClient.exe".into(),
                    "AnyDesk.exe".into(),
                    "rustdesk.exe".into(),
                ]
            });
        let procs_add = procs.clone();

        v_flex()
            .gap(px(14.0))
            // 实时前台远控感知 + 唯一主色一键释放卡键急救卡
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
                                    .gap(px(2.5))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("前台远控会话实时感知与急救"))
                                            .child(if is_rem {
                                                pulsing_status_pill("rem-live-dot", pal.accent, format!("远控前台：{active_proc}"), pal)
                                            } else {
                                                status_pill(pal.success, "本机本地焦点", pal)
                                            }),
                                    )
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(if ime_clean {
                                        "输入法净化守卫已激活 · 若远控切回后出现 Ctrl/Alt/Win 卡键请立即点击右侧急救"
                                    } else {
                                        "自动识别主流远程桌面与远控客户端，放行组合键隧道并防止修饰键卡死"
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(
                                        std_button("rem-flush-now", "一键释放卡键急救", BTN_H_STANDARD)
                                            .primary()
                                            .icon(t3k_btn_icon("zap"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "remote.emergencyFlush",
                                                    json!({}),
                                                    "已执行修饰键与输入态紧急冲刷，卡键已释放".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("rem-reset-def", "恢复默认", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "remote.resetDefaults",
                                                    json!({}),
                                                    "已恢复远程控制增强默认设置",
                                                    "remote_boost",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            )
            // 受管远控软件进程白名单（1px 扁平无嵌套行）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("受管远控客户端进程名单 ({})", procs.len())))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(div().flex_1().child(Input::new(&self.remote_proc_input).cleanable(true)))
                            .child(
                                std_button("rem-add-proc", "添加进程", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let p = this.remote_proc_input.read(cx).value().trim().to_string();
                                        if p.is_empty() {
                                            this.toast_text = Some(("请输入远控软件进程名（如 ToDesk.exe / rustdesk.exe）".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        let mut next = procs_add.clone();
                                        if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                            next.push(p);
                                        }
                                        this.remote_proc_input.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.invoke_host_action_and_refresh(
                                            "remote.updateSettings",
                                            json!({ "targetProcesses": next }),
                                            "已添加受管远控软件进程",
                                            "remote_boost",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .child(flat_divider(pal))
                            .children(procs.iter().enumerate().map(|(i, p)| {
                                let p_rm = p.clone();
                                let list_now = procs.clone();
                                h_flex()
                                    .h(px(34.0))
                                    .px(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(lucide_svg("cast", 13.5).text_color(pal.text_muted))
                                            .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(p.clone())),
                                    )
                                    .child(
                                        flat_trash_button(
                                            SharedString::from(format!("rem-rm-p-{i}")),
                                            "移除进程",
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = list_now.clone();
                                            next.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                            this.invoke_host_action_and_refresh(
                                                "remote.updateSettings",
                                                json!({ "targetProcesses": next }),
                                                "已移除远控客户端进程",
                                                "remote_boost",
                                                cx,
                                            );
                                        })),
                                    )
                            })),
                    ),
            )
    }
}
