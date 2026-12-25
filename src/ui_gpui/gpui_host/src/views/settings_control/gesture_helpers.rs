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

/// 判断裸段是否为合法方向轨迹编码（由 `-` 分隔的 1+ 个 8 方向令牌）
pub(super) fn is_direction_track_code(bare_upper: &str) -> bool {
    if bare_upper.is_empty() {
        return false;
    }
    let mut count = 0usize;
    for seg in bare_upper.split('-') {
        let valid = matches!(
            seg,
            "U" | "D" | "L" | "R" | "UL" | "UR" | "DL" | "DR" | "LU" | "RU" | "LD" | "RD"
        );
        if !valid {
            return false;
        }
        count += 1;
    }
    count > 0
}

/// 将轨迹末端后缀归一化为 7 种规范编码字面量（与 C++ `GestureInputPolicy.h` 100% 同构）
pub(super) fn canonical_stroke_suffix(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "LCLICK" => Some("LClick"),
        "MCLICK" => Some("MClick"),
        "RCLICK" => Some("RClick"),
        "WHEELUP" => Some("WheelUp"),
        "WHEELDOWN" => Some("WheelDown"),
        "X1CLICK" => Some("X1Click"),
        "X2CLICK" => Some("X2Click"),
        _ => None,
    }
}

/// 从已剥离前缀的裸编码中拆分 `(方向轨迹, 可选规范末端后缀)`：
/// 仅当前半段是合法方向轨迹且后半段属于 7 种合法后缀之一时才识别为轨迹后缀，
/// 严格保证纯摇杆 `LCLICK`/`RCLICK`/`MCLICK` 与纯滚轮 `WHEELUP`/`WHEELDOWN` 绝不被误判。
pub(super) fn split_gesture_suffix(bare: &str) -> (&str, Option<&'static str>) {
    if let Some(pos) = bare.rfind('+') {
        let head = bare[..pos].trim();
        let tail = bare[pos + 1..].trim();
        let head_upper = head.to_ascii_uppercase();
        if is_direction_track_code(&head_upper) {
            if let Some(suf) = canonical_stroke_suffix(tail) {
                return (head, Some(suf));
            }
        }
    }
    (bare, None)
}

/// 判定轨迹末端后缀是否与当前主触发按键同键冲突（严禁同键自叠）
pub(super) fn stroke_suffix_conflicts_with_trigger(trigger_btn: &str, suffix: &str) -> bool {
    let Some(canon) = canonical_stroke_suffix(suffix) else {
        return false;
    };
    matches!(
        (trigger_btn, canon),
        ("right", "RClick")
            | ("middle", "MClick")
            | ("left", "LClick")
            | ("x1", "X1Click")
            | ("x2", "X2Click")
    )
}

/// 轨迹末端修饰键可选药丸元数据（SSOT，对齐 Issue #272，字面量直调 tr_zh_str 兼容静态 i18n 扫描）
pub(super) fn stroke_suffix_choices() -> [(Option<&'static str>, String); 8] {
    [
        (None, i18n::tr_zh_str("无")),
        (Some("LClick"), i18n::tr_zh_str("左键")),
        (Some("MClick"), i18n::tr_zh_str("中键")),
        (Some("RClick"), i18n::tr_zh_str("右键")),
        (Some("WheelUp"), i18n::tr_zh_str("滚轮上")),
        (Some("WheelDown"), i18n::tr_zh_str("滚轮下")),
        (Some("X1Click"), i18n::tr_zh_str("侧键 X1")),
        (Some("X2Click"), i18n::tr_zh_str("侧键 X2")),
    ]
}

/// 计算末端修饰键药丸项的禁用提示（返回 `None` 表示当前可选）
pub(super) fn stroke_suffix_disabled_tip(
    has_dir_track: bool,
    trigger_btn: &str,
    suffix: Option<&str>,
) -> Option<String> {
    if !has_dir_track {
        Some(i18n::tr_zh_str("请先录制或选择方向轨迹"))
    } else if suffix.is_some_and(|s| stroke_suffix_conflicts_with_trigger(trigger_btn, s)) {
        Some(i18n::tr_zh_str("不能与当前主触发键相同"))
    } else {
        None
    }
}

/// 将已验证的方向段串拆分为可视方向箭头列表（供编辑器预览胶囊渲染）
pub(super) fn direction_track_arrows(track_upper: &str) -> Vec<String> {
    if !is_direction_track_code(track_upper) {
        return Vec::new();
    }
    track_upper
        .split('-')
        .filter(|s| !s.is_empty())
        .map(|seg| match seg {
            "U" => "↑",
            "D" => "↓",
            "L" => "←",
            "R" => "→",
            "UL" | "LU" => "↖",
            "UR" | "RU" => "↗",
            "DL" | "LD" => "↙",
            "DR" | "RD" => "↘",
            other => other,
        })
        .map(String::from)
        .collect()
}

/// 将 7 种轨迹末端后缀格式化为人类可读本地化名称（零 Emoji）
pub(super) fn format_stroke_suffix_label(suffix: &str) -> String {
    match canonical_stroke_suffix(suffix) {
        Some("LClick") => i18n::tr_zh_str("左键"),
        Some("MClick") => i18n::tr_zh_str("中键"),
        Some("RClick") => i18n::tr_zh_str("右键"),
        Some("WheelUp") => i18n::tr_zh_str("滚轮上"),
        Some("WheelDown") => i18n::tr_zh_str("滚轮下"),
        Some("X1Click") => i18n::tr_zh_str("侧键X1"),
        Some("X2Click") => i18n::tr_zh_str("侧键X2"),
        _ => suffix.to_string(),
    }
}

/// 判断手势编码是否为双键摇杆手势（`RButton+LClick` / `LButton+RClick` / `RButton+MClick`）
pub(super) fn is_rocker_gesture_code(code: &str) -> bool {
    let (_, _, _, bare) = parse_gesture_code_parts(code);
    matches!(bare.as_str(), "LCLICK" | "RCLICK" | "MCLICK")
}

/// 判断手势编码是否为桌面/任务栏空白处左键双击 (`LDBL`)
pub(super) fn is_empty_space_double_click_code(code: &str) -> bool {
    let (_, _, _, bare) = parse_gesture_code_parts(code);
    bare == "LDBL"
}

/// 判断手势编码是否为 32 点自由/几何形状编码（如 `SHAPE:circle` / `Middle+SHAPE:custom_1`）
pub(super) fn is_shape_gesture_code(code: &str) -> bool {
    let (_, _, _, bare) = parse_gesture_code_parts(code);
    bare.len() > 6 && bare.starts_with("SHAPE:")
}

/// 提取规范化小写自由形状 ID（如 `SHAPE:circle` -> `Some("circle")`）
pub(super) fn extract_shape_id(code: &str) -> Option<String> {
    let (_, _, _, bare) = parse_gesture_code_parts(code);
    bare.strip_prefix("SHAPE:")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

/// 将内置几何形状 ID 映射为本地化显示名称（自定义形状返回 None 供外层回查名称）
pub(super) fn builtin_shape_display_name(shape_id: &str) -> Option<String> {
    match shape_id.trim().to_ascii_lowercase().as_str() {
        "circle" => Some(i18n::tr_zh_str("圆形")),
        "square" => Some(i18n::tr_zh_str("方形")),
        "triangle" => Some(i18n::tr_zh_str("三角形")),
        "check" => Some(i18n::tr_zh_str("对勾")),
        "z_shape" => Some(i18n::tr_zh_str("Z 字形")),
        "alpha" => Some(i18n::tr_zh_str("阿尔法环")),
        _ => None,
    }
}

/// 将方向段编码（如 `D-R`）格式化为可视化箭头串（如 `↓ →`）
fn format_direction_track_arrows(track_upper: &str) -> String {
    track_upper
        .split('-')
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
}

/// 将手势编码美化为 (前缀徽章文本, 可视方向箭头轨迹) — 零彩色 Emoji，优雅格式化摇杆与轨迹末端后缀手势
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

    // 桌面/任务栏空白处左键双击专属人性化呈现（零 Emoji）
    if bare == "LDBL" {
        return (
            prefix_parts.join(" + "),
            i18n::t_or_str(
                "gesture.emptySpaceDoubleClick.shortLabel",
                "左键双击空白处",
                "Double-Click Empty Space",
            ),
        );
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
            if btn == "left" {
                i18n::t_or_str("gesture.rocker.shortLeftMiddle", "左键+中点", "L-Hold + M-Click")
            } else {
                i18n::t_or_str("gesture.rocker.shortRightMiddle", "右键+中点", "R-Hold + M-Click")
            },
        );
    }

    match btn {
        "middle" => prefix_parts.push(i18n::tr_zh_str("中键")),
        "x1" => prefix_parts.push(i18n::tr_zh_str("侧键X1")),
        "x2" => prefix_parts.push(i18n::tr_zh_str("侧键X2")),
        "left" => prefix_parts.push(i18n::tr_zh_str("左键")),
        _ => {}
    }

    let (track_part, suffix_opt) = split_gesture_suffix(&bare);
    let track = if bare.is_empty() {
        i18n::tr_zh_str("未设置")
    } else if let Some(shape_id) = extract_shape_id(code) {
        builtin_shape_display_name(&shape_id).unwrap_or_else(|| i18n::tr_zh_str("自由形状"))
    } else if bare == "WHEELUP" {
        i18n::tr_zh_str("滚轮上")
    } else if bare == "WHEELDOWN" {
        i18n::tr_zh_str("滚轮下")
    } else if bare == "CLICK" {
        i18n::tr_zh_str("单击")
    } else if let Some(suf) = suffix_opt {
        format!(
            "{} + {}",
            format_direction_track_arrows(track_part),
            format_stroke_suffix_label(suf)
        )
    } else {
        format_direction_track_arrows(&bare)
    };

    (prefix_parts.join(" + "), track)
}

/// 判断手势编码是否命中分类筛选 ("all" | "right" | "shape" | "rocker" | "suffix" | "middle" | "xbutton" | "edge" | "wheel")
pub(super) fn gesture_mapping_matches_category(code: &str, cat: &str) -> bool {
    if cat == "all" {
        return true;
    }
    let (edge, btn, _mods, bare) = parse_gesture_code_parts(code);
    let (_track, suffix_opt) = split_gesture_suffix(&bare);
    match cat {
        "shape" => is_shape_gesture_code(code),
        "rocker" => is_rocker_gesture_code(code),
        "suffix" => suffix_opt.is_some(),
        "wheel" => {
            bare == "WHEELUP"
                || bare == "WHEELDOWN"
                || matches!(suffix_opt, Some("WheelUp" | "WheelDown"))
        }
        "edge" => edge.is_some(),
        "middle" => btn == "middle",
        "xbutton" => btn == "x1" || btn == "x2",
        "right" => {
            edge.is_none()
                && btn == "right"
                && bare != "WHEELUP"
                && bare != "WHEELDOWN"
                && !is_rocker_gesture_code(code)
                && !is_empty_space_double_click_code(code)
                && !is_shape_gesture_code(code)
        }
        _ => true,
    }
}

/// 推导手势编码依赖的 C++ 触发器键名
pub(super) fn gesture_required_trigger_key(code: &str) -> &'static str {
    let (edge, btn, _mods, bare) = parse_gesture_code_parts(code);
    if bare == "LDBL" {
        // 空白处左键双击走独立零开销原子通道，绝不依赖也不拉起右键或左键拖拽触发器
        return "";
    }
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

/// 双向将内置预设手势名称/描述实时翻译为当前 16 语种（兼容磁盘已存旧中文或旧英文预设，绝不误改用户自定义名）
pub(super) fn localize_gesture_preset_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // 1. 优先以中文唯一事实源直查全 16 语种词典（含自定义语言包热覆盖）
    let translated = i18n::tr_zh_str(trimmed);
    if translated != trimmed {
        return translated;
    }
    // 2. 兼容老用户在英文环境下初始化 config.json 写入的英文预设名/描述：规整至中文真源再译为当前语种
    let canonical_zh = match trimmed {
        "Back" => Some("后退"),
        "Forward" => Some("前进"),
        "Previous Virtual Desktop" => Some("上一个虚拟桌面"),
        "Next Virtual Desktop" => Some("下一个虚拟桌面"),
        "Volume Up" => Some("调高系统音量"),
        "Volume Down" => Some("调低系统音量"),
        "Copy" => Some("复制"),
        "Paste" => Some("粘贴"),
        "Close Tab" => Some("关闭标签页"),
        "Restore Closed Tab" => Some("恢复关闭的标签页"),
        "Previous Tab" => Some("上一个标签页"),
        "Next Tab" => Some("下一个标签页"),
        "Previous Track" => Some("上一曲"),
        "Next Track" => Some("下一曲"),
        "Play / Pause" => Some("播放/暂停"),
        "Toggle System Mute" => Some("系统静音切换"),
        "Scroll to Top" => Some("回到顶部"),
        "Scroll to Bottom" => Some("滚动到底部"),
        "Maximize / Restore" => Some("最大化/还原"),
        "Minimize" => Some("最小化"),
        "Close Window" => Some("关闭窗口"),
        "Refresh" => Some("刷新"),
        "New Tab" => Some("新建标签页"),
        "Show Desktop" => Some("显示桌面"),
        "Task View" => Some("任务视图"),
        "Take Screenshot" => Some("屏幕截图"),
        "Quick Translate" => Some("划词翻译"),
        "Cut" => Some("剪切"),
        "Select All" => Some("全选"),
        "Undo" => Some("撤销"),
        "Hard Refresh" => Some("强制刷新"),
        "Task Manager" => Some("任务管理器"),
        "Brightness Up" => Some("调高屏幕亮度"),
        "Brightness Down" => Some("调低屏幕亮度"),
        "Active App Volume Up" => Some("调高当前应用音量"),
        "Active App Volume Down" => Some("调低当前应用音量"),
        "Mute Active App" => Some("静音当前应用"),
        "Refresh Desktop" => Some("刷新桌面"),
        "Open File Explorer" => Some("打开此电脑"),
        "Instant Search" => Some("全局秒搜"),
        "Toggle Desktop Icons" => Some("切换桌面图标"),
        "Show Desktop (Double-Click)" => Some("双击空白处显示桌面"),
        "Navigate back in browser or file explorer" => Some("网页/浏览器/文件管理器后退"),
        "Navigate forward in browser or file explorer" => Some("网页/浏览器/文件管理器前进"),
        "Hold right button and scroll up to switch to previous virtual desktop" => {
            Some("按住右键向上滚动滚轮切换至上一个虚拟桌面")
        }
        "Hold right button and scroll down to switch to next virtual desktop" => {
            Some("按住右键向下滚动滚轮切换至下一个虚拟桌面")
        }
        "Hold Right button, swipe up, then scroll up to raise system volume" => {
            Some("按住右键向上划出不松手并向上滚动滚轮，连续调高系统音量")
        }
        "Hold Right button, swipe up, then scroll down to lower system volume" => {
            Some("按住右键向上划出不松手并向下滚动滚轮，连续调低系统音量")
        }
        "Hold Right button, swipe left, then tap Left click to copy selection" => {
            Some("按住右键向左划出不松手轻点左键，单手快速复制选中内容")
        }
        "Hold Right button, swipe right, then tap Left click to paste from clipboard" => {
            Some("按住右键向右划出不松手轻点左键，单手快速粘贴剪贴板内容")
        }
        "Hold Right button and tap Left click to go back (supports repeated taps)" => {
            Some("按住右键不松轻点左键快速后退（支持连点）")
        }
        "Hold Left button without dragging and tap Right click to go forward" => {
            Some("按住左键不拖动轻点右键快速前进")
        }
        "Hold Right button and tap Middle click to close the active tab or document" => {
            Some("按住右键不松轻点中键快速关闭当前标签页或文档")
        }
        "Hold Left button without dragging and tap Middle click to reopen closed tab" => {
            Some("按住左键不拖动轻点中键，快速恢复最近关闭的标签页")
        }
        "Scroll up at the bottom screen edge to raise system volume" => {
            Some("光标移至屏幕底边向上滚动滚轮，单手快速调高系统音量")
        }
        "Scroll down at the bottom screen edge to lower system volume" => {
            Some("光标移至屏幕底边向下滚动滚轮，单手快速调低系统音量")
        }
        "Scroll up at the top screen edge to switch to previous tab" => {
            Some("光标移至屏幕顶边向上滚动滚轮，快速切换至上一个标签页")
        }
        "Scroll down at the top screen edge to switch to next tab" => {
            Some("光标移至屏幕顶边向下滚动滚轮，快速切换至下一个标签页")
        }
        "Global media previous track (middle button swipe left)" => {
            Some("全局多媒体上一曲 (鼠标中键向左滑动)")
        }
        "Global media next track (middle button swipe right)" => {
            Some("全局多媒体下一曲 (鼠标中键向右滑动)")
        }
        "Hold Middle button and swipe up to play or pause media globally" => {
            Some("按住鼠标中键向上滑动，全局控制多媒体播放或暂停")
        }
        "Hold Middle button and swipe down to mute or unmute system volume" => {
            Some("按住鼠标中键向下滑动，全局一键静音或恢复系统音量")
        }
        "Hold Right button, swipe up, then tap Middle click to mute or unmute system volume" => {
            Some("按住右键向上划出不松手轻点中键，一键静音或恢复系统音量")
        }
        "Hold Right button, swipe up, then tap Left click to scroll to top" => {
            Some("按住右键向上划出不松手轻点左键，跨应用一键回到顶部")
        }
        "Hold Right button, swipe down, then tap Left click to scroll to bottom" => {
            Some("按住右键向下划出不松手轻点左键，跨应用一键滚动到底部")
        }
        "Hold Right button, swipe right, then scroll up to switch to previous tab" => {
            Some("按住右键向右划出不松手向上滚动滚轮，连续切换至上一个标签页")
        }
        "Hold Right button, swipe right, then scroll down to switch to next tab" => {
            Some("按住右键向右划出不松手向下滚动滚轮，连续切换至下一个标签页")
        }
        "Maximize or restore active window" => Some("最大化或还原当前窗口"),
        "Minimize active window" => Some("最小化当前窗口"),
        "Close active tab or document" => Some("关闭当前标签页或文档"),
        "Reopen recently closed tab" => Some("重新打开最近关闭的标签页 (如 Chrome/Edge 恢复标签)"),
        "Close active window or application" => Some("关闭当前活动窗口或应用程序"),
        "Switch to next tab" => Some("切换到下一个标签页"),
        "Switch to previous tab" => Some("切换到上一个标签页"),
        "Refresh current view" => Some("刷新页面"),
        "Open new tab" => Some("新建标签页"),
        "Show or hide desktop" => Some("一键显示/隐藏桌面"),
        "Open Windows Task View" => Some("打开 Windows 任务视图"),
        "Trigger Tools3000 screenshot" => Some("唤起 Tools3000 屏幕截图"),
        "Draw T-shape (L-R-D) to translate selected or clipboard text" => {
            Some("画 T 形（←→↓）翻译当前选中或剪贴板中的文字")
        }
        "Cut selected content" => Some("剪切选中内容"),
        "Select all content" => Some("全选当前内容"),
        "Undo last action" => Some("撤销上一步操作"),
        "Hard refresh bypassing cache" => Some("强制刷新忽略缓存"),
        "Open Windows Task Manager" => Some("打开 Windows 任务管理器"),
        "Increase brightness of the display under cursor" => Some("提高光标所在显示器的硬件亮度"),
        "Decrease brightness of the display under cursor" => Some("降低光标所在显示器的硬件亮度"),
        "Scroll up at the right screen edge to raise active app volume" => {
            Some("在屏幕右边缘向上滚动滚轮，独立调高当前应用音量")
        }
        "Scroll down at the right screen edge to lower active app volume" => {
            Some("在屏幕右边缘向下滚动滚轮，独立调低当前应用音量")
        }
        "Swipe left from the right screen edge to mute or unmute the active app" => {
            Some("在屏幕右边缘向左滑动，一键静音或恢复当前应用音量")
        }
        "Restore recently closed browser tab" => Some("恢复最近关闭的标签页 (浏览器专用)"),
        "Paste from clipboard" => Some("粘贴 (浏览器 Profile 中下右映射为粘贴)"),
        "Refresh desktop icons and layout" => Some("刷新桌面图标与排列"),
        "Open Windows File Explorer" => Some("快速打开 Windows 资源管理器"),
        "Open Tools3000 instant file & content search" => Some("呼出 Tools3000 文件与内容搜索"),
        "Minimize all windows to show desktop" => Some("一键最小化所有窗口显示桌面"),
        "Switch to previous virtual desktop" => Some("向左滑动切换至上一个虚拟桌面"),
        "Switch to next virtual desktop" => Some("向右滑动切换至下一个虚拟桌面"),
        "Show or restore desktop" => Some("快速显示桌面或还原"),
        "Double-click empty desktop space to hide or show desktop icons" => {
            Some("在 Windows 桌面空白处左键双击，一键隐藏或显示桌面图标")
        }
        "Double-click empty taskbar space to show or restore desktop" => {
            Some("在 Windows 任务栏空白处左键双击，一键最小化或还原全部窗口")
        }
        _ => None,
    };
    if let Some(zh) = canonical_zh {
        return i18n::tr_zh_str(zh);
    }
    trimmed.to_string()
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
        localize_gesture_preset_text(raw_name)
    } else if !detail.is_empty() {
        detail.clone()
    } else {
        badge.clone()
    };
    (name, badge, detail)
}

/// 统一按规范化顺序拼装完整手势编码: `[Edge+][Mods+][Trigger+]Bare[+Suffix]`
pub(super) fn rebuild_gesture_code(
    edge: Option<&'static str>,
    btn: &'static str,
    mods: &[&'static str],
    bare_up: &str,
    suffix: Option<&'static str>,
) -> String {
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
            if (bare_up == "RCLICK" || bare_up == "MCLICK") && suffix.is_none() {
                out.push_str("LButton+");
            } else {
                out.push_str("Left+");
            }
        }
        _ => {
            if (bare_up == "LCLICK" || bare_up == "MCLICK") && suffix.is_none() {
                out.push_str("RButton+");
            }
        }
    }
    let bare_pretty = if let Some(sid) = bare_up.strip_prefix("SHAPE:") {
        format!("SHAPE:{}", sid.trim().to_ascii_lowercase())
    } else {
        match bare_up {
            "WHEELUP" => "WheelUp".to_string(),
            "WHEELDOWN" => "WheelDown".to_string(),
            "CLICK" => "Click".to_string(),
            "LDBL" => "LDBL".to_string(),
            "LCLICK" => "LClick".to_string(),
            "RCLICK" => "RClick".to_string(),
            "MCLICK" => "MClick".to_string(),
            other => other.to_string(),
        }
    };
    out.push_str(&bare_pretty);
    if let Some(suf) = suffix {
        if is_direction_track_code(bare_up) && !stroke_suffix_conflicts_with_trigger(btn, suf) {
            out.push('+');
            out.push_str(suf);
        }
    }
    out
}

/// 手势编辑器：向手势编码追加方向段（最多 8 段，防相邻重复，自动保留末端后缀）或替换为滚轮/单击
pub(super) fn append_gesture_direction(current: &str, token: &str) -> Result<String, String> {
    let (edge, btn, mods, bare_up) = parse_gesture_code_parts(current);
    let (track_part, suffix_opt) = split_gesture_suffix(&bare_up);
    if matches!(token, "WheelUp" | "WheelDown" | "Click") {
        return Ok(rebuild_gesture_code(
            edge,
            btn,
            &mods,
            &token.to_ascii_uppercase(),
            None,
        ));
    }
    if track_part.is_empty()
        || track_part.starts_with("SHAPE:")
        || matches!(
            track_part,
            "WHEELUP" | "WHEELDOWN" | "CLICK" | "LDBL" | "LCLICK" | "RCLICK" | "MCLICK"
        )
    {
        return Ok(rebuild_gesture_code(
            edge,
            btn,
            &mods,
            &token.to_ascii_uppercase(),
            None,
        ));
    }
    let segs: Vec<&str> = track_part.split('-').filter(|s| !s.is_empty()).collect();
    if let Some(last) = segs.last() {
        if last.eq_ignore_ascii_case(token) {
            return Err(i18n::tr_zh_str("相邻两段方向不能相同，请选择其他方向段"));
        }
    }
    if segs.len() >= 8 {
        return Err(i18n::tr_zh_str("单条手势轨迹最多支持 8 段方向"));
    }
    let next_track = format!("{track_part}-{}", token.to_ascii_uppercase());
    Ok(rebuild_gesture_code(edge, btn, &mods, &next_track, suffix_opt))
}

/// 手势编辑器：退格删除最后一段方向（保留前缀；轨迹仍有剩余方向时保留后缀，清空方向时一并清后缀）
pub(super) fn pop_gesture_direction(current: &str) -> String {
    let (edge, btn, mods, bare_up) = parse_gesture_code_parts(current);
    if bare_up.is_empty() || bare_up.starts_with("SHAPE:") {
        return rebuild_gesture_code(edge, btn, &mods, "", None);
    }
    let (track_part, suffix_opt) = split_gesture_suffix(&bare_up);
    let mut segs: Vec<&str> = track_part.split('-').filter(|s| !s.is_empty()).collect();
    segs.pop();
    let next_track = segs.join("-");
    let next_suffix = if next_track.is_empty() { None } else { suffix_opt };
    rebuild_gesture_code(edge, btn, &mods, &next_track, next_suffix)
}

/// 检测手势编码与已有映射之间的精确冲突或「真正由即时触发引起的」前缀抢占冲突
/// 注意：
///   1. 双方都未开启 `instantExecute` 时，`D` 与 `D-R`、`U` 与 `U+LClick` 属于完全正常共存，绝不误报！
///   2. `U` 与 `U+LClick` 终止动作不同，绝不报精确冲突；仅当无后缀短轨迹开启了即时触发时才提示可能抢占。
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
    let (track, suffix) = split_gesture_suffix(&bare);
    let mut exact_hit: Option<String> = None;
    let mut prefix_hits: Vec<String> = Vec::new();
    let is_dir_track = is_direction_track_code(track);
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
        let (otrack, osuffix) = split_gesture_suffix(&obare);
        let other_name = m
            .pointer("/action/name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(other_code)
            .to_string();
        if otrack == track && osuffix == suffix {
            exact_hit = Some(other_name);
        } else if is_dir_track && is_direction_track_code(otrack) {
            let other_instant = m
                .get("instantExecute")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            // 仅无后缀的即时触发规则才会在划动途中抢跑截断更长轨迹或同起手带后缀轨迹
            let other_preempts_cur = osuffix.is_none()
                && other_instant
                && (track.starts_with(&format!("{otrack}-"))
                    || (track == otrack && suffix.is_some()));
            let cur_preempts_other = suffix.is_none()
                && editing_instant
                && (otrack.starts_with(&format!("{track}-"))
                    || (otrack == track && osuffix.is_some()));
            if other_preempts_cur || cur_preempts_other {
                let (_, pretty_other) = format_gesture_code_pretty(other_code);
                prefix_hits.push(format!("{other_name} ({pretty_other})"));
            }
        }
    }
    (exact_hit, prefix_hits)
}

/// 手势编辑器：设置、切换或清除轨迹末端修饰后缀（自动阻断与主触发键冲突的同键自叠）
pub(super) fn set_gesture_code_suffix(code: &str, suffix: Option<&str>) -> String {
    let (edge, btn, mods, bare_up) = parse_gesture_code_parts(code);
    let (track, existing_suffix) = split_gesture_suffix(&bare_up);
    if !is_direction_track_code(track) {
        return code.trim().to_string();
    }
    match suffix {
        None => rebuild_gesture_code(edge, btn, &mods, track, None),
        Some(raw) => {
            let Some(canon) = canonical_stroke_suffix(raw) else {
                return rebuild_gesture_code(edge, btn, &mods, track, existing_suffix);
            };
            if stroke_suffix_conflicts_with_trigger(btn, canon) {
                return rebuild_gesture_code(edge, btn, &mods, track, existing_suffix);
            }
            rebuild_gesture_code(edge, btn, &mods, track, Some(canon))
        }
    }
}

/// 手势编辑器：切换/设置前缀（边缘 / 按键 / 修饰键）并保持现有裸轨迹与兼容末端后缀
pub(super) fn set_gesture_code_prefix(
    current: &str,
    next_edge: Option<Option<&'static str>>,
    next_btn: Option<&'static str>,
    toggle_mod: Option<&'static str>,
) -> String {
    let (mut edge, mut btn, mut mods, bare_up) = parse_gesture_code_parts(current);
    let (track, suffix_opt) = split_gesture_suffix(&bare_up);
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
    let safe_suffix = suffix_opt.filter(|s| !stroke_suffix_conflicts_with_trigger(btn, s));
    rebuild_gesture_code(edge, btn, &mods, track, safe_suffix)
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
                    m.get("gestureCode")
                        .and_then(Value::as_str)
                        .map(|c| c.eq_ignore_ascii_case(code))
                        .unwrap_or(false)
                }) {
                    let is_enabled = hit.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                    if !is_enabled {
                        // Aitiy 分层覆盖契约：应用 Profile 显式禁用了该手势时立即阻断，绝不回退全局
                        return GestureSandboxResult {
                            code: code.to_string(),
                            matched: false,
                            action_name: String::new(),
                            action_detail: String::new(),
                            profile_name: pname.to_string(),
                            backend_verified: false,
                        };
                    }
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
    if is_empty_space_double_click_code(code) {
        // 空白处左键双击独立运行，绝不修改任务栏默认禁用的右键直通状态，也绝不误启左键拖拽手势
        return if trigger_states.is_object() {
            trigger_states.clone()
        } else {
            json!({})
        };
    }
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

/// 常见桌面浏览器进程名白名单（与 C++ `isKnownBrowserProcessName` 1:1 严格同构，Issue #481）
const BROWSER_PROCESS_NAMES: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "arc.exe",
    "zen.exe",
    "waterfox.exe",
    "floorp.exe",
    "librewolf.exe",
    "thorium.exe",
    "chromium.exe",
    "360chrome.exe",
    "360chromex.exe",
    "360se.exe",
    "qqbrowser.exe",
    "sogouexplorer.exe",
    "quark.exe",
    "centbrowser.exe",
    "yandex.exe",
    "iexplore.exe",
];

pub(super) fn is_browser_process_name(proc_name: &str) -> bool {
    let norm = normalize_exe_name(proc_name);
    if norm.is_empty() {
        return false;
    }
    let with_exe = if norm.ends_with(".exe") {
        norm
    } else {
        format!("{norm}.exe")
    };
    BROWSER_PROCESS_NAMES
        .iter()
        .any(|p| p.eq_ignore_ascii_case(&with_exe))
}

/// 构建新建应用专属 Profile 的初始负载，附带在 `gesture.updateScopeRules` 单事务 `initProfile` 字段中落盘：
/// - 若目标 Profile 已存在或名称为空，返回 None；
/// - 否则基于 `default` Profile 深拷贝，并对常见浏览器将单划 U/D 预置为「回到顶部 (48)」/「滚动到底部 (49)」。
pub(super) fn build_app_initial_profile(
    profiles: &[Value],
    prof_name: &str,
    process_name: &str,
) -> Option<Value> {
    if prof_name.is_empty()
        || profiles
            .iter()
            .any(|p| p.get("name").and_then(Value::as_str) == Some(prof_name))
    {
        return None;
    }
    let default_p = profiles
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some("default"));
    let mut base_maps = default_p
        .and_then(|p| p.get("mappings"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let base_trigs = default_p
        .and_then(|p| p.get("triggerStates"))
        .cloned()
        .unwrap_or_else(|| json!({}));

    if is_browser_process_name(process_name) {
        let mut saw_u = false;
        let mut saw_d = false;
        let top_action = json!({
            "type": 2,
            "name": builtin_command_label(48),
            "description": "",
            "builtinCmd": 48,
        });
        let bottom_action = json!({
            "type": 2,
            "name": builtin_command_label(49),
            "description": "",
            "builtinCmd": 49,
        });
        for item in &mut base_maps {
            let code = item
                .get("gestureCode")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if code.eq_ignore_ascii_case("U") {
                saw_u = true;
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("action".into(), top_action.clone());
                }
            } else if code.eq_ignore_ascii_case("D") {
                saw_d = true;
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("action".into(), bottom_action.clone());
                }
            }
        }
        if !saw_u {
            base_maps.push(json!({
                "gestureCode": "U",
                "enabled": true,
                "action": top_action,
            }));
        }
        if !saw_d {
            base_maps.push(json!({
                "gestureCode": "D",
                "enabled": true,
                "action": bottom_action,
            }));
        }
    }

    Some(json!({
        "name": prof_name,
        "mappings": base_maps,
        "triggerStates": base_trigs,
    }))
}

/// 组装带可选 `initProfile` 的 `gesture.updateScopeRules` 原子载荷
pub(super) fn build_update_scope_rules_payload(
    rules: Vec<Value>,
    init_profile: Option<Value>,
) -> Value {
    match init_profile {
        Some(ip) => json!({ "rules": rules, "initProfile": ip }),
        None => json!({ "rules": rules }),
    }
}

/// 鼠标手势规则表的容器宽度三档自适应布局模式（解耦整窗宽度与三栏内嵌右侧容器真实宽度）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GestureTableLayoutMode {
    /// 宽容器（detail_w >= 720 * scale）：标准 5 列对齐表，列 2 动作名称保底 >= 160px
    WideFiveCol,
    /// 中容器（440 * scale <= detail_w < 720 * scale，覆盖 1080P@125% 默认窗口）：
    /// 3 段双层紧凑行（左:轨迹预览 | 中:上行动名+徽章 / 下行快捷键键帽或内置命令+说明 | 右:开关+操作），彻底根治叠字与出界
    MediumStackedContent,
    /// 极窄容器（detail_w < 440 * scale 或整窗窄态）：垂直卡片流
    NarrowCard,
}

/// 根据设置窗口视口宽度、左侧导航折叠态、Master 目标树堆叠态与 UI 缩放因子，
/// 计算右侧手势规则表卡片内部真实可用宽度，并决定三档容器自适应布局模式。
pub(super) fn resolve_gesture_table_layout_mode(
    viewport_w: f32,
    sidebar_collapsed: bool,
    master_stacked: bool,
    ui_scale: f32,
) -> GestureTableLayoutMode {
    let scale = ui_scale.clamp(0.85, 1.5);
    if master_stacked {
        return GestureTableLayoutMode::NarrowCard;
    }
    let sidebar_w = if sidebar_collapsed {
        0.0
    } else {
        (228.0 * scale).round()
    };
    let canvas_outer_w = (viewport_w - sidebar_w).clamp(0.0, crate::views::settings_view::SETTINGS_CANVAS_MAX_W);
    let canvas_inner_w = (canvas_outer_w - 56.0).max(0.0);
    // Master 目标树 216px + gap 14px + 规则表卡片左右内边距 30px = 260px
    let detail_inner_w = (canvas_inner_w - 260.0).max(0.0);

    if detail_inner_w >= 720.0 * scale {
        GestureTableLayoutMode::WideFiveCol
    } else if detail_inner_w >= 420.0 * scale {
        GestureTableLayoutMode::MediumStackedContent
    } else {
        GestureTableLayoutMode::NarrowCard
    }
}

#[cfg(test)]
mod gesture_rules_app_profile_tests {
    use super::*;

    #[test]
    fn browser_process_detection_covers_edge_chrome_and_ignores_non_browsers() {
        for browser in [
            "msedge.exe",
            "MSEDGE",
            "chrome.exe",
            "firefox.exe",
            "brave.exe",
            "opera.exe",
            "vivaldi.exe",
            "arc.exe",
            "zen.exe",
            "waterfox.exe",
            "floorp.exe",
            "librewolf.exe",
            "thorium.exe",
            "chromium.exe",
            "360chrome.exe",
            "360chromex.exe",
            "360se.exe",
            "qqbrowser.exe",
            "sogouexplorer.exe",
            "quark.exe",
            "centbrowser.exe",
            "yandex.exe",
            "iexplore.exe",
        ] {
            assert!(
                is_browser_process_name(browser),
                "expected known browser to match: {browser}"
            );
        }
        assert!(!is_browser_process_name("code.exe"));
        assert!(!is_browser_process_name("notepad.exe"));
        assert!(!is_browser_process_name("explorer.exe"));
        assert!(!is_browser_process_name(""));
    }

    #[test]
    fn browser_initial_profile_overrides_u_d_to_scroll_top_bottom_and_preserves_other_mappings() {
        let profiles = vec![json!({
            "name": "default",
            "mappings": [
                {
                    "gestureCode": "U",
                    "enabled": true,
                    "action": { "type": 2, "name": "最大化", "description": "最大化或还原当前窗口", "builtinCmd": 2 }
                },
                {
                    "gestureCode": "D",
                    "enabled": true,
                    "action": { "type": 2, "name": "最小化", "description": "最小化当前窗口", "builtinCmd": 3 }
                },
                {
                    "gestureCode": "L",
                    "enabled": true,
                    "action": { "type": 0, "name": "后退", "description": "", "keyStroke": "Alt+Left" }
                }
            ],
            "triggerStates": { "rightDrag": true }
        })];

        let init = build_app_initial_profile(&profiles, "app_msedge.exe", "msedge.exe")
            .expect("should build initial profile for Edge");
        assert_eq!(init["name"], "app_msedge.exe");
        let maps = init["mappings"].as_array().unwrap();
        let u = maps.iter().find(|m| m["gestureCode"] == "U").unwrap();
        let d = maps.iter().find(|m| m["gestureCode"] == "D").unwrap();
        let l = maps.iter().find(|m| m["gestureCode"] == "L").unwrap();
        assert_eq!(u["action"]["type"], 2);
        assert_eq!(u["action"]["builtinCmd"], 48);
        assert_eq!(u["action"]["description"], "");
        assert_eq!(d["action"]["type"], 2);
        assert_eq!(d["action"]["builtinCmd"], 49);
        assert_eq!(d["action"]["description"], "");
        assert_eq!(l["action"]["keyStroke"], "Alt+Left");

        // Non-browser app keeps default U/D untouched
        let non_browser = build_app_initial_profile(&profiles, "app_code.exe", "code.exe")
            .expect("should build initial profile for VS Code");
        let u_code = non_browser["mappings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["gestureCode"] == "U")
            .unwrap();
        assert_eq!(u_code["action"]["builtinCmd"], 2);

        // Existing profile returns None to avoid overwriting customized gestures
        let existing = vec![profiles[0].clone(), init.clone()];
        assert!(build_app_initial_profile(&existing, "app_msedge.exe", "msedge.exe").is_none());

        // Atomic payload embeds initProfile cleanly
        let payload = build_update_scope_rules_payload(vec![json!({"id": "r1"})], Some(init));
        assert!(payload.get("initProfile").is_some());
        assert_eq!(payload["rules"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn gesture_preset_texts_translate_cleanly_in_english_and_preserve_custom_names() {
        let _guard = crate::i18n::TEST_LOCALE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::i18n::set_locale_state("en-US", Some("en"), Some(false), Some(""), Some(std::collections::HashMap::new()));

        let has_han = |s: &str| s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
        for zh_preset in [
            "撤销",
            "强制刷新",
            "任务管理器",
            "调高屏幕亮度",
            "调低屏幕亮度",
            "关闭当前标签页",
            "系统静音切换",
            "回到顶部",
            "滚动到底部",
            "上一个标签页",
            "下一个标签页",
            "按住右键向上划出不松手轻点中键，一键静音或恢复系统音量",
            "按住右键向上划出不松手轻点左键，跨应用一键回到顶部",
            "按住右键向右划出不松手向上滚动滚轮，连续切换至上一个标签页",
        ] {
            let localized = localize_gesture_preset_text(zh_preset);
            assert!(
                !has_han(&localized),
                "Preset '{}' leaked Han characters in English locale: '{}'",
                zh_preset,
                localized
            );
        }

        // 用户自定义手势名必须原样保留，绝不误改
        assert_eq!(localize_gesture_preset_text("我的专属财务宏"), "我的专属财务宏");
        assert_eq!(localize_gesture_preset_text("My Custom Macro"), "My Custom Macro");

        // 切回中文时，英文初始化的老预设也必须反向译为中文
        crate::i18n::set_locale_state("zh-CN", Some("zh"), Some(false), Some(""), Some(std::collections::HashMap::new()));
        assert_eq!(localize_gesture_preset_text("Undo"), "撤销");
        assert_eq!(localize_gesture_preset_text("Brightness Up"), "调高屏幕亮度");
        assert_eq!(localize_gesture_preset_text("Toggle Desktop Icons"), "切换桌面图标");
        assert_eq!(localize_gesture_preset_text("Show Desktop (Double-Click)"), "双击空白处显示桌面");

        // 空白处左键双击 (LDBL) 编码展示、触发器隔离与任务栏右键直通保护校验
        assert!(is_empty_space_double_click_code("LDBL"));
        assert!(is_empty_space_double_click_code("ldbl"));
        assert!(!is_empty_space_double_click_code("L"));
        assert_eq!(gesture_required_trigger_key("LDBL"), "");
        let tb_trigs = ensure_trigger_enabled_for_code(
            &json!({ "right": "disabled", "left": "default" }),
            "LDBL",
        );
        assert_eq!(tb_trigs["right"], "disabled");
        assert_eq!(tb_trigs["left"], "default");
        assert!(gesture_mapping_matches_category("LDBL", "all"));
        assert!(!gesture_mapping_matches_category("LDBL", "right"));
        let (pfx_zh, lbl_zh) = format_gesture_code_pretty("LDBL");
        assert_eq!(pfx_zh, "");
        assert_eq!(lbl_zh, "左键双击空白处");
    }

    #[test]
    fn gesture_table_layout_mode_prevents_overlap_on_1080p_125_and_mid_width_windows() {
        // Issue #298 典型复现环境：1920x1080@125% 默认窗口宽 ~1040 DIP、侧边栏展开、未到 980px 窄断点
        // 右侧表格可用宽仅 ~496 DIP，绝不可进入 5 列模式把动作名称挤成 0px 叠在快捷键上！
        assert_eq!(
            resolve_gesture_table_layout_mode(1040.0, false, false, 1.0),
            GestureTableLayoutMode::MediumStackedContent
        );
        assert_eq!(
            resolve_gesture_table_layout_mode(1140.0, false, false, 1.08),
            GestureTableLayoutMode::MediumStackedContent
        );
        // 1920px 最大化窗或收起左侧边栏后宽裕容器自动升级 5 列对齐表
        assert_eq!(
            resolve_gesture_table_layout_mode(1360.0, false, false, 1.0),
            GestureTableLayoutMode::WideFiveCol
        );
        assert_eq!(
            resolve_gesture_table_layout_mode(1060.0, true, false, 1.0),
            GestureTableLayoutMode::WideFiveCol
        );
        // 高倍率 130% 缩放下 1360px 窗（1360 - 296 = 1064 <= 1400，detail_inner_w=748 < 720*1.3=936）
        // 也会自动保持双层紧凑行杜绝大号字体与键帽挤爆
        assert_eq!(
            resolve_gesture_table_layout_mode(1360.0, false, false, 1.3),
            GestureTableLayoutMode::MediumStackedContent
        );
        // 2K 宽屏（1920px）即使 130% 缩放，统一 1400px 容器下（1400 - 56 - 260 = 1084 >= 936）可升级 5 列对齐表
        assert_eq!(
            resolve_gesture_table_layout_mode(1920.0, false, false, 1.3),
            GestureTableLayoutMode::WideFiveCol
        );
        // 窄窗堆叠态切垂直卡片流
        assert_eq!(
            resolve_gesture_table_layout_mode(920.0, false, true, 1.0),
            GestureTableLayoutMode::NarrowCard
        );
    }
}

