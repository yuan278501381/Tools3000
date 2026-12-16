// ─────────────────────────────────────────────────────────────────────────────
// settings_control/gesture_helpers.rs — 鼠标手势编码解析、冲突检测、摇杆预设与本地沙盒匹配
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// Lua 本地自动化默认 10 项真实权限键名（严格 1:1 对齐 src/core/lua/LuaEngine.cpp parseLuaPermissions）
pub(super) const DEFAULT_LUA_PERMISSIONS: &[&str] = &[
    "keyboard",
    "mouse",
    "clipboard",
    "window",
    "shell",
    "fs",
    "ui",
    "url",
    "screen",
    "log",
];

/// Lua 权限勾选目录（键名 + 中英文标签，严格对齐 LuaEngine.cpp t3k.* 模块，兼容旧版 easy.* / tools3000.*）
pub(super) const LUA_PERMISSION_SPECS: &[(&str, &str, &str)] = &[
    ("keyboard", "模拟键盘 (keyboard)", "Keyboard (keyboard)"),
    ("mouse", "模拟鼠标 (mouse)", "Mouse (mouse)"),
    ("clipboard", "剪贴板 (clipboard)", "Clipboard (clipboard)"),
    ("window", "窗口控制 (window)", "Window (window)"),
    ("shell", "外部程序 (shell)", "Shell (shell)"),
    ("fs", "本地文件 (fs)", "File System (fs)"),
    ("ui", "提示与弹窗 (ui)", "UI & Toast (ui)"),
    ("url", "URL 编解码 (url)", "URL (url)"),
    ("screen", "屏幕像素 (screen)", "Screen (screen)"),
    ("log", "诊断日志 (log)", "Log (log)"),
];

/// 将后端或草稿中的 Lua 权限数组规范化为 LuaEngine.cpp 真实识别的键名集合
pub(super) fn extract_lua_permissions(raw: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = raw.and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str() {
                let norm = s.trim().to_ascii_lowercase();
                if LUA_PERMISSION_SPECS.iter().any(|(k, _, _)| *k == norm)
                    && !out.iter().any(|x| x == &norm)
                {
                    out.push(norm);
                }
            }
        }
    }
    if out.is_empty() {
        return DEFAULT_LUA_PERMISSIONS.iter().map(|s| (*s).to_string()).collect();
    }
    out
}

/// 兼容解析 ScopeRule.matchMode（对齐 C++ ScopeRule::MatchMode: 0=Exact, 1=Wildcard, 2=Regex，兼容字符串回显）
pub(super) fn parse_scope_match_mode(val: Option<&Value>) -> u8 {
    match val {
        Some(Value::Number(n)) => match n.as_i64() {
            Some(2) => 2,
            Some(1) => 1,
            _ => 0,
        },
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "regex" => 2,
            "wildcard" => 1,
            _ => 0,
        },
        _ => 0,
    }
}

/// 根据「使用正则表达式匹配」开关与进程名/类名/窗口标题输入内容确定 ScopeRule.matchMode 枚举值
pub(super) fn resolve_scope_match_mode_with_title(
    use_regex: bool,
    proc_pattern: &str,
    class_pattern: &str,
    title_pattern: &str,
) -> u8 {
    if use_regex {
        2
    } else if proc_pattern.contains('*')
        || proc_pattern.contains('?')
        || class_pattern.contains('*')
        || class_pattern.contains('?')
        || title_pattern.contains('*')
        || title_pattern.contains('?')
    {
        1
    } else {
        0
    }
}

/// 兼容 3 参版本：根据「使用正则表达式匹配」开关与输入内容确定 ScopeRule.matchMode 枚举值
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn resolve_scope_match_mode(use_regex: bool, proc_pattern: &str, class_pattern: &str) -> u8 {
    resolve_scope_match_mode_with_title(use_regex, proc_pattern, class_pattern, "")
}

/// 生成安全的 ScopeRule ID 种子（剥离正则与路径元字符并合并连续下划线）
pub(super) fn sanitize_scope_rule_key_seed(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_us = false;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            prev_us = false;
        } else if !prev_us && !out.is_empty() {
            out.push('_');
            prev_us = true;
        }
    }
    let trimmed = out.trim_end_matches('_');
    if trimmed.is_empty() {
        "rule".to_string()
    } else {
        trimmed.chars().take(32).collect()
    }
}

/// 鼠标按键 5 枚紧凑触发药丸（默认首屏直接展示，零阅读噪音）
pub(super) const GESTURE_MOUSE_TRIGGER_PILLS: &[(&str, &str)] = &[
    ("right", "右键拖拽"),
    ("middle", "中键拖拽"),
    ("xbutton1", "侧键 X1"),
    ("xbutton2", "侧键 X2"),
    ("left", "左键拖拽"),
];

/// 屏幕边缘 3×4 紧凑触发矩阵（展开后仅 3 行，彻底取代 17 行竖墙）
pub(super) const GESTURE_EDGE_TRIGGER_GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "边缘滑动",
        &[
            ("edge_top_slide", "上边缘"),
            ("edge_bottom_slide", "下边缘"),
            ("edge_left_slide", "左边缘"),
            ("edge_right_slide", "右边缘"),
        ],
    ),
    (
        "边缘滚轮",
        &[
            ("edge_top_wheel", "上边缘"),
            ("edge_bottom_wheel", "下边缘"),
            ("edge_left_wheel", "左边缘"),
            ("edge_right_wheel", "右边缘"),
        ],
    ),
    (
        "边缘中键",
        &[
            ("edge_top_middle_click", "上边缘"),
            ("edge_bottom_middle_click", "下边缘"),
            ("edge_left_middle_click", "左边缘"),
            ("edge_right_middle_click", "右边缘"),
        ],
    ),
];

/// 鼠标手势 17 项真实触发器清单（100% 对齐 C++ GestureProfile::triggerStates 协议）
pub(super) const GESTURE_TRIGGER_SPECS: &[(&str, &str, &str)] = &[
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


/// 解析手势编码为 (屏幕边缘, 触发按键, 修饰键列表, 裸方向编码大写)
pub(super) fn parse_gesture_code_parts(code: &str) -> (Option<&'static str>, &'static str, Vec<&'static str>, String) {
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
        } else if let Some(rest) = upper
            .strip_prefix("LEFT+")
            .or_else(|| upper.strip_prefix("LBUTTON+"))
        {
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

/// 判断手势编码是否为双键摇杆手势（`RButton+LClick` / `LButton+RClick` / `RButton+MClick`）
pub(super) fn is_rocker_gesture_code(code: &str) -> bool {
    let (_, _, _, bare) = parse_gesture_code_parts(code);
    matches!(bare.as_str(), "LCLICK" | "RCLICK" | "MCLICK")
}

/// 将手势编码美化为 (前缀徽章文本, 可视方向箭头轨迹) — 零彩色 Emoji，优雅格式化摇杆手势
pub(super) fn format_gesture_code_pretty(code: &str) -> (String, String) {
    let (edge, btn, mods, bare) = parse_gesture_code_parts(code);
    let mut prefix_parts: Vec<String> = Vec::new();
    if let Some(e) = edge {
        prefix_parts.push(match e {
            "top" => i18n::tr_zh_str("上边缘"),
            "bottom" => i18n::tr_zh_str("下边缘"),
            "left" => i18n::tr_zh_str("左边缘"),
            "right" => i18n::tr_zh_str("右边缘"),
            _ => i18n::tr_zh_str("边缘"),
        });
    }
    for m in mods {
        prefix_parts.push(m.to_string());
    }

    // 双键摇杆手势专属人性化呈现（杜绝裸露 RButton+LClick / LButton+RClick / RButton+MClick 英文编码）
    if bare == "LCLICK" {
        return (
            prefix_parts.join(" + "),
            i18n::t_or_str("gesture.rocker.shortRightLeft", "右键+左点", "R-Hold + L-Click"),
        );
    }
    if bare == "RCLICK" {
        return (
            prefix_parts.join(" + "),
            i18n::t_or_str("gesture.rocker.shortLeftRight", "左键+右点", "L-Hold + R-Click"),
        );
    }
    if bare == "MCLICK" {
        return (
            prefix_parts.join(" + "),
            i18n::t_or_str("gesture.rocker.shortRightMiddle", "右键+中点", "R-Hold + M-Click"),
        );
    }

    match btn {
        "middle" => prefix_parts.push(i18n::tr_zh_str("中键")),
        "x1" => prefix_parts.push(i18n::tr_zh_str("侧键X1")),
        "x2" => prefix_parts.push(i18n::tr_zh_str("侧键X2")),
        "left" => prefix_parts.push(i18n::tr_zh_str("左键")),
        _ => {}
    }

    let track = if bare.is_empty() {
        i18n::tr_zh_str("未设置")
    } else if bare == "WHEELUP" {
        i18n::tr_zh_str("滚轮上")
    } else if bare == "WHEELDOWN" {
        i18n::tr_zh_str("滚轮下")
    } else if bare == "CLICK" {
        i18n::tr_zh_str("单击")
    } else {
        bare.split('-')
            .filter(|seg| !seg.is_empty())
            .map(|seg| match seg {
                "U" => "↑".to_string(),
                "D" => "↓".to_string(),
                "L" => "←".to_string(),
                "R" => "→".to_string(),
                "UL" | "LU" => "↖".to_string(),
                "UR" | "RU" => "↗".to_string(),
                "DL" | "LD" => "↙".to_string(),
                "DR" | "RD" => "↘".to_string(),
                "WHEELUP" => i18n::tr_zh_str("滚轮上"),
                "WHEELDOWN" => i18n::tr_zh_str("滚轮下"),
                "CLICK" => i18n::tr_zh_str("单击"),
                other => other.to_string(),
            })
            .collect::<Vec<String>>()
            .join(" ")
    };

    (prefix_parts.join(" + "), track)
}

/// 判断手势编码是否命中分类筛选 ("all" | "right" | "rocker" | "middle" | "xbutton" | "edge" | "wheel")
pub(super) fn gesture_mapping_matches_category(code: &str, cat: &str) -> bool {
    if cat == "all" {
        return true;
    }
    let (edge, btn, _mods, bare) = parse_gesture_code_parts(code);
    match cat {
        "rocker" => is_rocker_gesture_code(code),
        "wheel" => bare == "WHEELUP" || bare == "WHEELDOWN",
        "edge" => edge.is_some(),
        "middle" => btn == "middle",
        "xbutton" => btn == "x1" || btn == "x2",
        "right" => {
            edge.is_none()
                && btn == "right"
                && bare != "WHEELUP"
                && bare != "WHEELDOWN"
                && !is_rocker_gesture_code(code)
        }
        _ => true,
    }
}

/// 推导手势编码依赖的 C++ 触发器键名
pub(super) fn gesture_required_trigger_key(code: &str) -> &'static str {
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
pub(super) fn resolve_trigger_effective_enabled(
    profile: Option<&Value>,
    tid: &str,
    mappings: &[Value],
) -> (bool, String) {
    let raw = profile
        .and_then(|p| p.pointer(&format!("/triggerStates/{tid}")))
        .and_then(Value::as_str)
        .unwrap_or("default");
    match raw {
        "enabled" => (true, i18n::tr_zh_str("手动启用")),
        "disabled" => (false, i18n::tr_zh_str("已禁用")),
        _ => {
            let active = tid == "right"
                || mappings.iter().any(|m| {
                    m.get("enabled").and_then(Value::as_bool).unwrap_or(true)
                        && m.get("gestureCode")
                            .and_then(Value::as_str)
                            .map(|c| gesture_required_trigger_key(c) == tid)
                            .unwrap_or(false)
                });
            (
                active,
                if active {
                    i18n::tr_zh_str("自动启用")
                } else {
                    i18n::tr_zh_str("自动待机")
                },
            )
        }
    }
}

/// 将手势 Profile 内部名称转为易读中文显示名
pub(super) fn gesture_profile_display_name(name: &str) -> String {
    match name {
        "default" => i18n::tr_zh_str("全局默认"),
        "browser" => i18n::tr_zh_str("浏览器通用"),
        "special_desktop" => i18n::tr_zh_str("Windows 桌面"),
        "special_taskbar" => i18n::tr_zh_str("Windows 任务栏"),
        other => {
            if let Some(app) = other.strip_prefix("app_") {
                app.to_string()
            } else {
                other.to_string()
            }
        }
    }
}

/// 根据目标进程名或内置作用域标识解析高保真 Lucide 矢量图标（对齐旧版 ScopeTargetsSidebar）
pub(super) fn gesture_target_icon(proc_or_key: &str) -> &'static str {
    let p = proc_or_key.to_ascii_lowercase();
    if p == "global" || p == "default" || p == "browser"
        || p.contains("chrome") || p.contains("edge") || p.contains("firefox")
        || p.contains("browser") || p.contains("brave") || p.contains("vivaldi")
    {
        return "globe";
    }
    if p == "special_desktop" || p == "special:desktop" {
        return "monitor";
    }
    if p == "special_taskbar" || p == "special:taskbar" {
        return "layout-grid";
    }
    if p.contains("code") || p.contains("devenv") || p.contains("idea") || p.contains("studio") {
        return "code";
    }
    if p.contains("terminal") || p.contains("wt.exe") || p.contains("cmd") || p.contains("powershell") || p.contains("pwsh") {
        return "terminal";
    }
    if p.contains("word") || p.contains("wps") || p.contains("notepad") || p.contains("obsidian") {
        return "file-text";
    }
    if p.contains("explorer") {
        return "folder";
    }
    if p.contains("cad") || p.contains("acad") || p.contains("blender") || p.contains("solidworks") {
        return "compass";
    }
    if p.contains("game") || p.contains("steam") || p.contains("epic") || p.contains("league") {
        return "gamepad-2";
    }
    if p.contains("taskmgr") || p.contains("perfmon") {
        return "activity";
    }
    "app-window"
}

/// 精炼触发方式+方向短标签（紧贴动态轨迹画框，去除冗长描述）
pub(super) fn compact_gesture_badge(pfx: &str, pretty_track: &str) -> String {
    if pfx.is_empty() {
        pretty_track.to_string()
    } else if pretty_track.is_empty() {
        pfx.to_string()
    } else {
        format!("{pfx} · {pretty_track}")
    }
}

/// 提取手势嵌套 `action` 对象的可读摘要：(动作名, 类型微标签, 执行详情)
pub(super) fn format_gesture_action_summary(
    action: &Value,
    domains: &std::collections::HashMap<String, Value>,
) -> (String, String, String) {
    let atype = action.get("type").and_then(Value::as_i64).unwrap_or(0);
    let raw_name = action
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let (badge, detail) = match atype {
        0 => {
            let ks = action
                .get("keyStroke")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            (
                i18n::tr_zh_str("快捷键"),
                if ks.is_empty() {
                    i18n::tr_zh_str("未配置按键")
                } else {
                    ks.to_string()
                },
            )
        }
        1 => {
            let script = action
                .get("luaScript")
                .and_then(Value::as_str)
                .unwrap_or("");
            let first_line = script
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| i18n::tr_zh_str("Lua 自定义脚本"));
            let truncated: String = first_line.chars().take(48).collect();
            (i18n::tr_zh_str("Lua 脚本"), truncated)
        }
        2 => {
            let cmd_idx = action.get("builtinCmd").and_then(Value::as_i64).unwrap_or(0);
            let lbl = builtin_command_label(cmd_idx);
            let param = action
                .get("builtinParam")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let resolved_param = resolve_builtin_param_display(domains, cmd_idx, param);
            let det = if resolved_param.is_empty() {
                lbl.to_string()
            } else {
                format!("{lbl} · {resolved_param}")
            };
            (i18n::tr_zh_str("内置命令"), det)
        }
        3 => {
            let path = action
                .get("programPath")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let args = action
                .get("programArgs")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let mode_tag = match action.get("runMode").and_then(Value::as_str).unwrap_or("always_new") {
                "activate_or_run" => i18n::tr_zh_str("[激活/启动] "),
                "toggle_or_run" => i18n::tr_zh_str("[显隐切换] "),
                _ => String::new(),
            };
            let det = if args.is_empty() {
                format!("{mode_tag}{path}")
            } else {
                format!("{mode_tag}{path} {args}")
            };
            (
                i18n::tr_zh_str("运行程序"),
                if path.is_empty() {
                    i18n::tr_zh_str("未配置路径")
                } else {
                    det
                },
            )
        }
        4 => {
            let sh = action
                .get("shellType")
                .and_then(Value::as_str)
                .unwrap_or("powershell");
            let style = action
                .get("shellWindowStyle")
                .and_then(Value::as_str)
                .unwrap_or("keep_open");
            let cmd = action
                .get("shellCommand")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let truncated: String = cmd.chars().take(48).collect();
            let det = if truncated.is_empty() {
                if style == "keep_open" {
                    i18n::tr_zh_fmt_str("[{{sh}}] 在目标目录打开交互终端", &[("sh", &format!("{}", sh))])
                } else {
                    i18n::tr_zh_fmt_str("[{{sh}}] 未配置命令", &[("sh", &format!("{}", sh))])
                }
            } else {
                format!("[{sh}] {truncated}")
            };
            (i18n::tr_zh_str("Shell 命令"), det)
        }
        5 => (i18n::tr_zh_str("已禁用 · 屏蔽全局"), String::new()),
        6 => {
            let raw_text = action
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("");
            let single_line = raw_text
                .replace("\r\n", " ↵ ")
                .replace('\n', " ↵ ")
                .trim()
                .to_string();
            let det = if single_line.is_empty() {
                i18n::t_or_str("", "未配置文本", "No text configured")
            } else {
                single_line
            };
            (i18n::t_or_str("", "键入文本", "Type Text"), det)
        }
        _ => (i18n::tr_zh_str("动作"), String::new()),
    };

    let name = if !raw_name.is_empty() {
        raw_name.to_string()
    } else if !detail.is_empty() {
        detail.clone()
    } else {
        badge.clone()
    };
    (name, badge, detail)
}

/// 手势编辑器：向手势编码追加方向段（最多 8 段，防相邻重复）或替换为滚轮/单击
pub(super) fn append_gesture_direction(current: &str, token: &str) -> Result<String, String> {
    let trimmed = current.trim();
    let (prefix, bare) = match trimmed.rfind('+') {
        Some(pos) => (&trimmed[..=pos], trimmed[pos + 1..].trim()),
        None => ("", trimmed),
    };
    if matches!(token, "WheelUp" | "WheelDown" | "Click") {
        return Ok(format!("{prefix}{token}"));
    }
    let bare_up = bare.to_ascii_uppercase();
    if bare.is_empty()
        || matches!(
            bare_up.as_str(),
            "WHEELUP" | "WHEELDOWN" | "CLICK" | "LCLICK" | "RCLICK" | "MCLICK"
        )
    {
        return Ok(format!("{prefix}{token}"));
    }
    let segs: Vec<&str> = bare.split('-').filter(|s| !s.is_empty()).collect();
    if let Some(last) = segs.last() {
        if last.eq_ignore_ascii_case(token) {
            return Err(i18n::tr_zh_str("相邻两段方向不能相同，请选择其他方向段"));
        }
    }
    if segs.len() >= 8 {
        return Err(i18n::tr_zh_str("单条手势轨迹最多支持 8 段方向"));
    }
    Ok(format!("{prefix}{bare}-{token}"))
}

/// 手势编辑器：退格删除最后一段方向（保留前缀）
pub(super) fn pop_gesture_direction(current: &str) -> String {
    let trimmed = current.trim();
    let (prefix, bare) = match trimmed.rfind('+') {
        Some(pos) => (&trimmed[..=pos], trimmed[pos + 1..].trim()),
        None => ("", trimmed),
    };
    if bare.is_empty() {
        return prefix.to_string();
    }
    let mut segs: Vec<&str> = bare.split('-').filter(|s| !s.is_empty()).collect();
    segs.pop();
    format!("{prefix}{}", segs.join("-"))
}

/// 检测手势编码与已有映射之间的精确冲突或「真正由即时触发引起的」前缀抢占冲突
/// 注意：双方都未开启 `instantExecute` 时，`D` 与 `D-R` 属于完全正常共存，绝不误报！
pub(super) fn detect_gesture_conflicts(
    code: &str,
    mappings: &[Value],
    editing_idx: Option<usize>,
    editing_instant: bool,
) -> (Option<String>, Vec<String>) {
    let (edge, btn, mods, bare) = parse_gesture_code_parts(code);
    if bare.is_empty() {
        return (None, Vec::new());
    }
    let mut exact_hit: Option<String> = None;
    let mut prefix_hits: Vec<String> = Vec::new();
    let is_dir_track = !matches!(
        bare.as_str(),
        "WHEELUP" | "WHEELDOWN" | "CLICK" | "LCLICK" | "RCLICK" | "MCLICK"
    );
    for (idx, m) in mappings.iter().enumerate() {
        if editing_idx == Some(idx) {
            continue;
        }
        if !m.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
            continue;
        }
        let other_code = m.get("gestureCode").and_then(Value::as_str).unwrap_or("");
        let (oe, ob, omods, obare) = parse_gesture_code_parts(other_code);
        if oe != edge || ob != btn || omods != mods || obare.is_empty() {
            continue;
        }
        let other_name = m
            .pointer("/action/name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(other_code)
            .to_string();
        if obare == bare {
            exact_hit = Some(other_name);
        } else if is_dir_track
            && !matches!(
                obare.as_str(),
                "WHEELUP" | "WHEELDOWN" | "CLICK" | "LCLICK" | "RCLICK" | "MCLICK"
            )
        {
            let other_instant = m
                .get("instantExecute")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let shorter_is_instant = (bare.starts_with(&format!("{obare}-")) && other_instant)
                || (obare.starts_with(&format!("{bare}-")) && editing_instant);
            if shorter_is_instant {
                let (_, pretty_other) = format_gesture_code_pretty(other_code);
                prefix_hits.push(format!("{other_name} ({pretty_other})"));
            }
        }
    }
    (exact_hit, prefix_hits)
}

/// 手势编辑器：切换/设置前缀（边缘 / 按键 / 修饰键）并保持现有裸轨迹
pub(super) fn set_gesture_code_prefix(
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
        "left" => {
            if bare_up == "RCLICK" {
                out.push_str("LButton+");
            } else {
                out.push_str("Left+");
            }
        }
        _ => {
            if bare_up == "LCLICK" || bare_up == "MCLICK" {
                out.push_str("RButton+");
            }
        }
    }
    let bare_pretty = match bare_up.as_str() {
        "WHEELUP" => "WheelUp".to_string(),
        "WHEELDOWN" => "WheelDown".to_string(),
        "CLICK" => "Click".to_string(),
        "LCLICK" => "LClick".to_string(),
        "RCLICK" => "RClick".to_string(),
        "MCLICK" => "MClick".to_string(),
        other => other.to_string(),
    };
    out.push_str(&bare_pretty);
    out
}

/// 获取当前系统 Unix 毫秒时间戳
pub(super) fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 从 `gesture.getState` 域快照与同步时间推导 `(paused, remaining_secs, ignore_next)`
/// 兼容多种后端字段形态：`pauseRemainingSeconds` / `pauseRemainingMs` / `pausedUntilMs` / `ignoreNext`
pub(super) fn resolve_gesture_pause_status(
    gdom: Option<&Value>,
    synced_ms: u64,
    now_ms: u64,
) -> (bool, u64, bool) {
    let Some(dom) = gdom else {
        return (false, 0, false);
    };
    let paused = dom.get("paused").and_then(Value::as_bool).unwrap_or(false);
    let ignore_next = dom
        .get("ignoreNext")
        .or_else(|| dom.get("ignoreNextGesture"))
        .or_else(|| dom.get("ignoringNext"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let elapsed_ms = if synced_ms > 0 && now_ms >= synced_ms {
        now_ms - synced_ms
    } else {
        0
    };

    let remaining_secs = if let Some(until_ms) = dom
        .get("pausedUntilMs")
        .or_else(|| dom.get("pauseUntilMs"))
        .or_else(|| dom.get("pausedUntil"))
        .and_then(Value::as_u64)
        .filter(|&v| v > 1_000_000_000)
    {
        let target_ms = if until_ms < 10_000_000_000 {
            until_ms.saturating_mul(1000)
        } else {
            until_ms
        };
        if target_ms > now_ms {
            (target_ms - now_ms + 999) / 1000
        } else {
            0
        }
    } else if let Some(rem_ms) = dom
        .get("pauseRemainingMs")
        .or_else(|| dom.get("remainingPauseMs"))
        .and_then(Value::as_u64)
    {
        let left_ms = rem_ms.saturating_sub(elapsed_ms);
        if left_ms > 0 {
            (left_ms + 999) / 1000
        } else {
            0
        }
    } else if let Some(rem_s) = dom
        .get("pauseRemainingSec")
        .or_else(|| dom.get("pauseRemainingSeconds"))
        .or_else(|| dom.get("remainingSeconds"))
        .and_then(Value::as_u64)
    {
        rem_s.saturating_sub(elapsed_ms / 1000)
    } else {
        0
    };

    (paused || remaining_secs > 0, remaining_secs, ignore_next)
}

/// 将剩余暂停秒数格式化为精致人类可读倒计时（如 `剩余 14 分 20 秒` / `14m 20s left`）
pub(super) fn format_countdown_mmss(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    if mins > 0 {
        let m_s = mins.to_string();
        let s_s = format!("{rem:02}");
        fmt_bilingual(
            "剩余 {{m}} 分 {{s}} 秒",
            "{{m}}m {{s}}s left",
            &[("m", m_s.as_str()), ("s", s_s.as_str())],
        )
    } else {
        let s_s = rem.to_string();
        fmt_bilingual("剩余 {{s}} 秒", "{{s}}s left", &[("s", s_s.as_str())])
    }
}

/// 沙盒试画本地命中查表兜底（先查目标配置集，未命中则平滑回退全局默认，供 0ms 即时反馈与离线预览）
pub(super) fn lookup_local_gesture_match(
    profiles: &[Value],
    domains: &std::collections::HashMap<String, Value>,
    profile_name: &str,
    code: &str,
) -> GestureSandboxResult {
    let target = if profile_name.trim().is_empty() {
        "default"
    } else {
        profile_name.trim()
    };
    let search_order: Vec<&str> = if target == "default" {
        vec!["default"]
    } else {
        vec![target, "default"]
    };

    for pname in search_order {
        if let Some(prof) = profiles
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some(pname))
        {
            if let Some(maps) = prof.get("mappings").and_then(Value::as_array) {
                if let Some(hit) = maps.iter().find(|m| {
                    m.get("enabled").and_then(Value::as_bool).unwrap_or(true)
                        && m.get("gestureCode")
                            .and_then(Value::as_str)
                            .map(|c| c.eq_ignore_ascii_case(code))
                            .unwrap_or(false)
                }) {
                    let action = hit.get("action").unwrap_or(&Value::Null);
                    let (aname, abdg, adet) = format_gesture_action_summary(action, domains);
                    let detail = if adet.is_empty() { abdg } else { adet };
                    return GestureSandboxResult {
                        code: code.to_string(),
                        matched: true,
                        action_name: aname,
                        action_detail: detail,
                        profile_name: pname.to_string(),
                        backend_verified: false,
                    };
                }
            }
        }
    }

    GestureSandboxResult {
        code: code.to_string(),
        matched: false,
        action_name: String::new(),
        action_detail: String::new(),
        profile_name: target.to_string(),
        backend_verified: false,
    }
}


/// 确保目标手势编码对应的 triggerState 在提交 Profile 时已开启（不再处于 disabled）
/// 确保右键触发器未被显式禁用（摇杆方案套用/启用时保护右键通道，同时绝不误开左键拖拽触发）
pub(super) fn ensure_right_trigger_not_disabled(trigger_states: &Value) -> Value {
    let mut next = if trigger_states.is_object() {
        trigger_states.clone()
    } else {
        json!({})
    };
    if let Some(obj) = next.as_object_mut() {
        if obj.get("right").and_then(Value::as_str) == Some("disabled") {
            obj.insert("right".to_string(), json!("enabled"));
        }
    }
    next
}

pub(super) fn ensure_trigger_enabled_for_code(trigger_states: &Value, code: &str) -> Value {
    if is_rocker_gesture_code(code) {
        return ensure_right_trigger_not_disabled(trigger_states);
    }
    let mut next = if trigger_states.is_object() {
        trigger_states.clone()
    } else {
        json!({})
    };
    let tid = gesture_required_trigger_key(code);
    if let Some(obj) = next.as_object_mut() {
        let cur = obj.get(tid).and_then(Value::as_str).unwrap_or("default");
        if cur == "disabled" || (tid != "right" && cur != "enabled") {
            obj.insert(tid.to_string(), json!("enabled"));
        }
    }
    next
}

/// 判断单条手势映射是否与预设中的摇杆规则语义等价
pub(super) fn rocker_rule_matches_mapping(rule: &RockerPresetRule, mapping: &Value) -> bool {
    let enabled = mapping.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    if !rule.enabled {
        return !enabled;
    }
    if !enabled {
        return false;
    }
    let Some(action) = mapping.get("action") else {
        return false;
    };
    let atype = action.get("type").and_then(Value::as_i64).unwrap_or(-1);
    match rule.action {
        RockerActionTemplate::SendKeys(ks) => {
            atype == 0
                && action
                    .get("keyStroke")
                    .and_then(Value::as_str)
                    .map(|v| v.trim().eq_ignore_ascii_case(ks))
                    .unwrap_or(false)
        }
        RockerActionTemplate::BuiltinCommand(idx) => {
            atype == 2 && action.get("builtinCmd").and_then(Value::as_i64) == Some(idx as i64)
        }
    }
}

/// 判断当前 Profile 映射集是否完整匹配某套经典摇杆场景预设
pub(super) fn matches_rocker_scenario_preset(mappings: &[Value], preset: &RockerScenarioPreset) -> bool {
    for rule in preset.rules {
        let found = mappings.iter().find(|m| {
            m.get("gestureCode")
                .and_then(Value::as_str)
                .map(|c| c.trim().eq_ignore_ascii_case(rule.gesture_code))
                .unwrap_or(false)
        });
        match found {
            Some(m) => {
                if !rocker_rule_matches_mapping(rule, m) {
                    return false;
                }
            }
            None => {
                if rule.enabled {
                    return false;
                }
            }
        }
    }
    true
}

/// 将经典摇杆场景预设以 upsert 方式合入当前 Profile 映射表（零影响任何非摇杆手势）
pub(super) fn apply_rocker_scenario_preset_to_mappings(
    mappings: &[Value],
    preset: &RockerScenarioPreset,
) -> (Vec<Value>, bool) {
    let mut next = mappings.to_vec();
    let mut has_enabled = false;
    for rule in preset.rules {
        if rule.enabled {
            has_enabled = true;
        }
        let name = i18n::t_or_str(rule.name_i18n_key, rule.name_zh, rule.name_en);
        let desc = i18n::t_or_str(rule.desc_i18n_key, rule.desc_zh, rule.desc_en);
        let action_obj = match rule.action {
            RockerActionTemplate::SendKeys(ks) => json!({
                "type": 0,
                "name": name,
                "description": desc,
                "keyStroke": ks,
            }),
            RockerActionTemplate::BuiltinCommand(idx) => json!({
                "type": 2,
                "name": name,
                "description": desc,
                "builtinCmd": idx,
            }),
        };
        if let Some(pos) = next.iter().position(|m| {
            m.get("gestureCode")
                .and_then(Value::as_str)
                .map(|c| c.trim().eq_ignore_ascii_case(rule.gesture_code))
                .unwrap_or(false)
        }) {
            let instant = next[pos]
                .get("instantExecute")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let silent = next[pos]
                .get("silentToast")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            next[pos] = json!({
                "enabled": rule.enabled,
                "instantExecute": instant,
                "silentToast": silent,
                "gestureCode": rule.gesture_code,
                "action": action_obj,
            });
        } else {
            next.push(json!({
                "enabled": rule.enabled,
                "instantExecute": false,
                "silentToast": false,
                "gestureCode": rule.gesture_code,
                "action": action_obj,
            }));
        }
    }
    (next, has_enabled)
}

/// 批量停用当前 Profile 中的全部摇杆手势规则（非摇杆手势 100% 保持原样）
pub(super) fn disable_all_rocker_mappings(mappings: &[Value]) -> (Vec<Value>, usize) {
    let mut next = mappings.to_vec();
    let mut disabled_count = 0usize;
    for m in &mut next {
        let code = m.get("gestureCode").and_then(Value::as_str).unwrap_or("");
        if is_rocker_gesture_code(code) {
            let was_enabled = m.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            if was_enabled {
                if let Some(obj) = m.as_object_mut() {
                    obj.insert("enabled".into(), json!(false));
                }
                disabled_count += 1;
            }
        }
    }
    (next, disabled_count)
}

