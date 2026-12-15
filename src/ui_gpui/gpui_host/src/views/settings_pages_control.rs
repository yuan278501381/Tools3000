// settings_pages_control.rs — 操控、窗口、搜索与系统增强 10 页专属工作台
// ─────────────────────────────────────────────────────────────────────────────
// 覆盖 10 页全量零遗漏重铸：
//   1. search             — 5态诊断 / 双内存 / MFT安装 / 驱动器勾选 / 排除48条 / 扩展名 / MCP标准JSON / 31条语法正则
//   2. gesture            — Type 1/3/4 无损保真 / 8段防重轨迹 / 冲突检测 / 51命令+#39#40联动 / 轨迹实时预览画布
//   3. hotcorner          — 交互式显示器舞台 / 51内置命令搜索 / 录键器 / 切换清脏输入
//   4. window_manager     — Workspaces完整CRUD / SnapZones多屏虚桌与布局CRUD / QuickSwitch重置与9键表 / 13+热键与边框预览
//   5. keyboard_remapper  — 修复无id编辑重复 / 5项校验保护 / 全量录键器 / 51命令联动 / CapsLock快捷控制
//   6. dialog_enhancer    — 全量应用记忆 / 固定工作区Pin / 目录浏览+别名 / 确认弹窗
//   7. file_locksmith     — 手动路径粘贴检测 / 右键状态胶囊 / 3枚架构特性徽标
//   8. keycast            — 6方位真实样式联动微预览舞台（位置/字号/透明度/对比度反色）
//   9. spotlight          — 3形态+3动效即时预览画廊 / 10水波纹+9流光可视化卡片网格
//  10. remote_boost       — targetClasses完整管理 / .exe自动补全 / 18默认进程 / ENG 0409状态 / 7热键透传徽标
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, px, rgb, AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    builtin_command_label as catalog_builtin_command_label, filter_builtin_commands,
    is_window_management_command, write_dotted_value, BuiltinCmdGroup, BUILTIN_COMMANDS,
    BUILTIN_CMD_GROUP_ORDER, COMMON_APP_PRESETS,
};

use super::gesture_studio::{render_gesture_stroke_preview, GesturePreviewOptions};
use super::{
    canonical_wm_action, default_demo_snap_layouts, extract_snap_layouts_array, flat_trash_button,
    format_bytes_human, icon_button, metric_tile, parse_hex_color, resolve_snap_layout_zones,
    selectable_chip, std_button, SettingsAppView, SnapLayoutModel,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{
    cached_mono_font_family, calibrated_rgb, find_accent_spec, hex_alpha, GpuiPalette,
};
use crate::ui_primitives::{
    aluminum_monitor_mockup, calm_dot_badge, compute_monitor_mockup_size, elevated_card,
    flat_divider, floating_shadows, format_monitor_aspect_badge, kbd_cap, kbd_combo,
    kbd_combo_compact, micro_tag, notice_banner, pulsing_status_pill, segmented_item,
    segmented_track, status_pill, t3k_btn_icon, truncated_text_with_tooltip, BTN_H_COMPACT,
    BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL, R_OVERLAY,
};

/// 独立微晶可点击快捷预设胶囊：为每个预设单键 / 组合键提供明确视觉边界与悬停高亮，
/// 彻底消除多组快捷键平铺粘连成一条长串的问题
fn clickable_kbd_preset_pill(
    id: SharedString,
    combo_or_key: &str,
    single_cap: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let hover_bg = pal.accent_soft;
    let hover_border = pal.accent;
    div()
        .id(id)
        .px(px(6.5))
        .py(px(3.5))
        .rounded(px(8.0))
        .bg(pal.surface_bg)
        .border_1()
        .border_color(pal.border_subtle)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).border_color(hover_border))
        .child(if single_cap {
            kbd_cap(combo_or_key, pal).into_any_element()
        } else {
            kbd_combo(combo_or_key, pal).into_any_element()
        })
}

// ═════════════════════════════════════════════════════════════════════════════
// 0. 常量单一事实源 & 局部异步回包队列（零改动 settings_view.rs）
// ═════════════════════════════════════════════════════════════════════════════

static CONTROL_ASYNC_QUEUE: OnceLock<Mutex<Vec<(String, Value)>>> = OnceLock::new();

pub(super) fn push_control_async(tag: impl Into<String>, val: Value, dirty: &super::AsyncWakeFlag) {
    let q = CONTROL_ASYNC_QUEUE.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut guard) = q.lock() {
        guard.push((tag.into(), val));
    }
    dirty.store(true, Ordering::Release);
}

const MAX_CUSTOM_EXCLUDED_PATHS: usize = 48;

/// Lua 本地自动化默认 11 项完整权限数组（严禁保存时丢失）
const DEFAULT_LUA_PERMISSIONS: &[&str] = &[
    "window",
    "clipboard",
    "input",
    "shell",
    "file",
    "process",
    "http",
    "notify",
    "system",
    "media",
    "tools3000",
];

/// 鼠标按键 5 枚紧凑触发药丸（默认首屏直接展示，零阅读噪音）
const GESTURE_MOUSE_TRIGGER_PILLS: &[(&str, &str)] = &[
    ("right", "右键拖拽"),
    ("middle", "中键拖拽"),
    ("xbutton1", "侧键 X1"),
    ("xbutton2", "侧键 X2"),
    ("left", "左键拖拽"),
];

/// 屏幕边缘 3×4 紧凑触发矩阵（展开后仅 3 行，彻底取代 17 行竖墙）
const GESTURE_EDGE_TRIGGER_GROUPS: &[(&str, &[(&str, &str)])] = &[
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

/// 屏幕触发角高频自定义组合键快捷预设
const HOTCORNER_QUICK_HOTKEYS: &[(&str, &str)] = &[
    ("Win", "开始菜单"),
    ("Win+Tab", "任务视图"),
    ("Win+D", "显示桌面"),
    ("Win+E", "资源管理器"),
    ("Ctrl+Shift+Esc", "任务管理器"),
];

/// 全局搜索全文检索 4 大常用格式类别预设（1:1 对齐 searchConstants.ts CONTENT_FORMAT_CATEGORIES）
const SEARCH_CONTENT_FORMAT_CATEGORIES: &[(&str, &str, &str, &[&str])] = &[
    (
        "code",
        "源代码与脚本",
        "code",
        &[
            "rs", "cpp", "c", "h", "hpp", "cs", "go", "ts", "tsx", "js", "jsx", "py", "java",
            "kt", "vue", "html", "css", "scss", "sql", "ps1", "sh", "bat", "lua", "php", "rb",
        ],
    ),
    (
        "docs",
        "文档与办公表格",
        "file-text",
        &[
            "txt", "md", "pdf", "docx", "doc", "xlsx", "xls", "pptx", "ppt", "csv", "tsv", "rtf",
            "wps", "et", "dps", "log", "tex", "epub", "eml",
        ],
    ),
    (
        "config",
        "配置与数据定义",
        "sliders-horizontal",
        &[
            "json", "jsonc", "yaml", "yml", "toml", "xml", "xaml", "ini", "cfg", "conf", "env",
            "properties", "proto", "graphql", "prisma", "reg",
        ],
    ),
    (
        "design",
        "工程图纸与矢量",
        "palette",
        &["svg", "dxf", "dwg", "psd", "ai", "cdr", "xmind"],
    ),
];

/// 远程控制默认 18 项常见客户端进程兜底名单
const DEFAULT_REMOTE_PROCESSES: &[&str] = &[
    "mstsc.exe",
    "msrdc.exe",
    "msrdcw.exe",
    "ToDesk.exe",
    "SunloginClient.exe",
    "AnyDesk.exe",
    "RustDesk.exe",
    "TeamViewer.exe",
    "vncviewer.exe",
    "parsec.exe",
    "Splashtop.exe",
    "UltraViewer_Desktop.exe",
    "vmware.exe",
    "vmware-vmx.exe",
    "VirtualBoxVM.exe",
    "vmconnect.exe",
    "uuremote.exe",
    "Moonlight.exe",
];

/// 远程控制默认 10 项受管窗口类名兜底名单
const DEFAULT_REMOTE_CLASSES: &[&str] = &[
    "TSSHELLWND",
    "IHWindowClass",
    "OPContainerClass",
    "SunloginMain",
    "SunloginRemote",
    "ToDesk_Main",
    "ToDesk_Remote",
    "anydesk",
    "RustDesk",
    "TeamViewer",
];

/// 远程控制 7 枚系统透传热键展示清单
const REMOTE_TUNNEL_HOTKEYS: &[(&str, &str)] = &[
    ("Win", "开始菜单"),
    ("Win+R", "运行框"),
    ("Win+E", "资源管理器"),
    ("Win+D", "显示桌面"),
    ("Win+X", "高级菜单"),
    ("Alt+Tab", "切换窗口"),
    ("Ctrl+Shift+Esc", "任务管理器"),
];

/// 窗口管理热键常量已迁移至高内聚子模块 `settings_pages_wm_tabs.rs`（14 项均衡 2 列网格 SSOT）。

/// 聚光灯 10 款点击水波纹样式视觉画廊元数据
const SPOTLIGHT_RIPPLE_GALLERY: &[(&str, &str, &str, &str)] = &[
    ("sparkle_burst", "星芒迸发", "清脆星光粒子四散爆发", "sparkles"),
    ("ripple_ring", "清澈涟漪环", "双层扩散水纹波圈", "compass"),
    ("target_pulse", "战术脉冲靶心", "精准十字准星锁定聚焦", "scan-text"),
    ("soft_glow", "微晶柔光晕", "柔和径向光斑轻柔扩散", "sun"),
    ("supernova", "超新星爆发", "高亮脉冲能量环疾速扩散", "zap"),
    ("emp_discharge", "电磁电弧放电", "高频折线电脉冲微放电", "cpu"),
    ("ink_droplet", "宣纸墨滴晕染", "中式淡雅水墨渐散涟漪", "palette"),
    ("hexagon_lock", "六边形蜂巢锁定", "几何六边形科技框微缩锁定", "boxes"),
    ("bubble_pop", "微气泡轻破", "多枚轻盈微泡上浮轻破", "layers"),
    ("mac_zoom", "弹性柔光圈", "阻尼弹跳光圈流畅回弹", "eye"),
];

/// 聚光灯 9 款鼠标流光轨迹样式视觉画廊元数据
const SPOTLIGHT_TRAIL_GALLERY: &[(&str, &str, &str, &str)] = &[
    ("sonar_pulses", "声纳脉冲光环", "等距呼吸脉冲光圈延展", "compass"),
    ("stardust_orbs", "星尘微光粒子", "细密微尘粒子随光标飘散", "sparkles"),
    ("quantum_lens", "量子折射透镜", "光学环折射渐变尾迹", "eye"),
    ("tesla_arc", "特斯拉电弧", "跃动高压电弧跟随轨迹", "zap"),
    ("zen_ink", "水墨丹青拖尾", "毛笔运笔粗细渐变墨痕", "pencil"),
    ("blueprint_grid", "工程蓝图网格", "精密制图坐标尾迹网格", "layout-grid"),
    ("morning_dew", "晨露轻泡", "清透水珠气泡自然消融", "sun"),
    ("aurora_ribbon", "极光流体丝带", "丝滑宽幅色彩丝带流淌", "layers"),
    ("classic_comet", "经典彗星流光", "锐利流畅彗星光束拖拽", "arrow-up-right"),
];

// ═════════════════════════════════════════════════════════════════════════════
// 1. 通用工具函数（零 Emoji、路径归一化、时间格式化、对比度计算、命令反查）
// ═════════════════════════════════════════════════════════════════════════════

/// 内置命令编号合法上限（0..=50 为 SSOT 常用命令表，51..=56 为扩展命令）
const MAX_BUILTIN_COMMAND_ID: i64 = 56;

/// 全量 BuiltinCommand 中文名称统一入口（优先查 SSOT 51 项，向下兼容 51..=56 扩展命令）
fn builtin_command_label(idx: i64) -> &'static str {
    if idx >= 0 && (idx as usize) < BUILTIN_COMMANDS.len() {
        return catalog_builtin_command_label(idx as usize, true);
    }
    match idx {
        51 => "原位翻译替换选中文本",
        52 => "唤起上下文超级面板",
        53 => "框选区域离线 OCR",
        54 => "框选区域原位译图",
        55 => "执行指定动作流",
        56 => "打开待办中心 (To Do)",
        _ => "未知内置命令",
    }
}

/// 根据内置命令编号与参数反查真实分屏布局名 (#39) 或工作区名 (#40)
fn resolve_builtin_param_display(
    domains: &std::collections::HashMap<String, Value>,
    cmd_idx: i64,
    param: &str,
) -> String {
    let trimmed = param.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if cmd_idx == 39 {
        if let Some(arr) = domains
            .get("window_manager")
            .and_then(extract_snap_layouts_array)
        {
            if let Some(found) = arr.iter().find(|l| {
                l.get("id")
                    .and_then(Value::as_str)
                    .map(|id| id == trimmed)
                    .unwrap_or(false)
            }) {
                if let Some(name) = found.get("name").and_then(Value::as_str) {
                    if !name.trim().is_empty() {
                        return name.trim().to_string();
                    }
                }
            }
        }
    } else if cmd_idx == 40 {
        if let Some(arr) = domains
            .get("window_manager")
            .and_then(|d| {
                d.pointer("/settings/workspaces/items")
                    .or_else(|| d.pointer("/settings/workspaces/list"))
            })
            .and_then(Value::as_array)
        {
            if let Some(found) = arr.iter().find(|w| {
                w.get("id")
                    .and_then(Value::as_str)
                    .map(|id| id == trimmed)
                    .unwrap_or(false)
            }) {
                if let Some(name) = found.get("name").and_then(Value::as_str) {
                    if !name.trim().is_empty() {
                        return name.trim().to_string();
                    }
                }
            }
        }
    }
    trimmed.to_string()
}

/// 标准化进程名（去引号与目录前缀，小写归一）
pub(super) fn normalize_exe_name(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = &s[1..s.len() - 1];
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = &s[pos + 1..];
    }
    s.trim().to_ascii_lowercase()
}

/// 按分号 / 英文逗号 / 中文逗号 / 换行拆分多个进程名并去重归一
fn parse_multi_process_names(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for seg in raw.split([';', ',', '，', '\r', '\n']) {
        let norm = normalize_exe_name(seg);
        if !norm.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
            out.push(norm);
        }
    }
    out
}

/// 远控进程名标准化（自动补全 `.exe` 后缀，例如 `moonlight` -> `moonlight.exe`）
fn normalize_remote_process_name(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = &s[1..s.len() - 1];
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = &s[pos + 1..];
    }
    let clean = s.trim();
    if clean.is_empty() {
        return String::new();
    }
    if clean.contains('.') {
        clean.to_string()
    } else {
        format!("{clean}.exe")
    }
}

/// Windows 路径归一化（去引号、统一反斜杠、去除末尾多余反斜杠但保留根盘符 `C:\`）
fn normalize_windows_path(raw: &str) -> String {
    let mut s = raw.trim();
    while s.len() >= 2 && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\''))) {
        s = s[1..s.len() - 1].trim();
    }
    if s.is_empty() {
        return String::new();
    }
    let replaced = s.replace('/', "\\");
    let is_unc = replaced.starts_with("\\\\");
    let mut collapsed = String::with_capacity(replaced.len());
    let mut prev_bs = false;
    for (idx, ch) in replaced.chars().enumerate() {
        if ch == '\\' {
            if is_unc && idx < 2 {
                collapsed.push('\\');
                prev_bs = true;
            } else if !prev_bs {
                collapsed.push('\\');
                prev_bs = true;
            }
        } else {
            collapsed.push(ch);
            prev_bs = false;
        }
    }
    let mut out = collapsed.trim().to_string();
    // 盘符大写归一，如 c:\foo -> C:\foo
    if out.len() >= 2 && out.as_bytes()[1] == b':' {
        if let Some(first) = out.chars().next() {
            if first.is_ascii_alphabetic() {
                out.replace_range(0..1, &first.to_ascii_uppercase().to_string());
            }
        }
    }
    // 根盘符 C: -> C:\；非根路径去掉末尾 \
    if out.len() == 2 && out.as_bytes()[1] == b':' {
        out.push('\\');
    } else if out.len() > 3 && out.ends_with('\\') {
        while out.len() > 3 && out.ends_with('\\') {
            out.pop();
        }
    }
    out
}

/// 解析分号或换行批量粘贴的多条路径
fn parse_multi_windows_paths(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for seg in raw.split([';', '\r', '\n']) {
        let norm = normalize_windows_path(seg);
        if !norm.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&norm)) {
            out.push(norm);
        }
    }
    out
}

/// 合并排除路径列表（大小写不敏感去重 + 上限保护）
fn merge_excluded_paths(
    existing: &[String],
    candidates: &[String],
    limit: usize,
) -> (Vec<String>, usize, usize, bool) {
    let mut next = existing.to_vec();
    let mut added = 0usize;
    let mut dup = 0usize;
    let mut capped = false;
    for raw in candidates {
        let norm = normalize_windows_path(raw);
        if norm.is_empty() {
            continue;
        }
        if next.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
            dup += 1;
            continue;
        }
        if next.len() >= limit {
            capped = true;
            break;
        }
        next.push(norm);
        added += 1;
    }
    (next, added, dup, capped)
}

/// 将 Unix 时间戳（兼容秒级或毫秒级）格式化为本地近似可读字符串 YYYY-MM-DD HH:MM
pub(super) fn format_unix_timestamp(ts_raw: i64) -> String {
    if ts_raw <= 0 {
        return String::new();
    }
    let secs = if ts_raw > 10_000_000_000 {
        ts_raw / 1000
    } else {
        ts_raw
    };
    // 采用 UTC+8 本地常用偏移展示，纯整数 Howard Hinnant 历法转换零依赖
    let local_secs = secs.saturating_add(8 * 3600);
    let days = local_secs.div_euclid(86_400);
    let rem = local_secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02}")
}

/// WCAG 相对亮度高对比反色（用于 Keycast modifierTextColor == "auto" 实时预览）
fn contrast_text_hex_for_bg(bg_hex: u32) -> u32 {
    let r = ((bg_hex >> 16) & 0xFF) as f32 / 255.0;
    let g = ((bg_hex >> 8) & 0xFF) as f32 / 255.0;
    let b = (bg_hex & 0xFF) as f32 / 255.0;
    let luma = 0.299 * r + 0.587 * g + 0.114 * b;
    if luma > 0.58 {
        0x111827
    } else {
        0xFFFFFF
    }
}

/// 校验是否为系统安全保留快捷键（严禁键盘映射绑定）
fn is_protected_system_combo(raw: &str) -> bool {
    let parts: Vec<String> = raw
        .split('+')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return false;
    }
    let has_ctrl = parts.iter().any(|p| p == "ctrl" || p == "control" || p == "lctrl" || p == "rctrl");
    let has_alt = parts.iter().any(|p| p == "alt" || p == "lalt" || p == "ralt");
    let has_win = parts.iter().any(|p| p == "win" || p == "lwin" || p == "rwin" || p == "meta" || p == "super");
    let has_del = parts.iter().any(|p| p == "delete" || p == "del");
    let has_l = parts.iter().any(|p| p == "l");
    (has_ctrl && has_alt && has_del) || (has_win && has_l && parts.len() == 2)
}

/// 判断组合键字符串是否包含至少 1 个修饰键 (Ctrl / Alt / Shift / Win)
fn combo_has_modifier(raw: &str) -> bool {
    let parts: Vec<String> = raw
        .split('+')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 2 {
        return false;
    }
    parts.iter().any(|p| {
        matches!(
            p.as_str(),
            "ctrl" | "control" | "lctrl" | "rctrl" | "alt" | "lalt" | "ralt" | "shift" | "lshift"
                | "rshift" | "win" | "lwin" | "rwin" | "meta" | "super"
        )
    })
}

/// 从 `window.getOpenWindows` 返回中去重提取运行中应用进程列表（统一复用全套件过滤 SSOT）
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
        if proc_norm.is_empty() || super::settings_modals::is_tools3000_suite_process(&proc_norm) {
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
fn resolve_trigger_effective_enabled(
    profile: Option<&Value>,
    tid: &str,
    mappings: &[Value],
) -> (bool, &'static str) {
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
                app.to_string()
            } else {
                other.to_string()
            }
        }
    }
}

/// 根据目标进程名或内置作用域标识解析高保真 Lucide 矢量图标（对齐旧版 ScopeTargetsSidebar）
fn gesture_target_icon(proc_or_key: &str) -> &'static str {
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
fn compact_gesture_badge(pfx: &str, pretty_track: &str) -> String {
    if pfx.is_empty() {
        pretty_track.to_string()
    } else if pretty_track.is_empty() {
        pfx.to_string()
    } else {
        format!("{pfx} · {pretty_track}")
    }
}

/// 提取手势嵌套 `action` 对象的可读摘要：(动作名, 类型微标签, 执行详情)
fn format_gesture_action_summary(
    action: &Value,
    domains: &std::collections::HashMap<String, Value>,
) -> (String, &'static str, String) {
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
                "快捷键",
                if ks.is_empty() {
                    "未配置按键".to_string()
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
                .unwrap_or("Lua 自定义脚本");
            let truncated: String = first_line.chars().take(48).collect();
            ("Lua 脚本", truncated)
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
            ("内置命令", det)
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
                "activate_or_run" => "[激活/启动] ",
                "toggle_or_run" => "[显隐切换] ",
                _ => "",
            };
            let det = if args.is_empty() {
                format!("{mode_tag}{path}")
            } else {
                format!("{mode_tag}{path} {args}")
            };
            (
                "运行程序",
                if path.is_empty() {
                    "未配置路径".to_string()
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
                    format!("[{sh}] 在目标目录打开交互终端")
                } else {
                    format!("[{sh}] 未配置命令")
                }
            } else {
                format!("[{sh}] {truncated}")
            };
            ("Shell 命令", det)
        }
        5 => ("已禁用 · 屏蔽全局", String::new()),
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

/// 手势编辑器：向手势编码追加方向段（最多 8 段，防相邻重复）或替换为滚轮/单击
fn append_gesture_direction(current: &str, token: &str) -> Result<String, &'static str> {
    let trimmed = current.trim();
    let (prefix, bare) = match trimmed.rfind('+') {
        Some(pos) => (&trimmed[..=pos], trimmed[pos + 1..].trim()),
        None => ("", trimmed),
    };
    if matches!(token, "WheelUp" | "WheelDown" | "Click") {
        return Ok(format!("{prefix}{token}"));
    }
    let bare_up = bare.to_ascii_uppercase();
    if bare.is_empty() || matches!(bare_up.as_str(), "WHEELUP" | "WHEELDOWN" | "CLICK") {
        return Ok(format!("{prefix}{token}"));
    }
    let segs: Vec<&str> = bare.split('-').filter(|s| !s.is_empty()).collect();
    if let Some(last) = segs.last() {
        if last.eq_ignore_ascii_case(token) {
            return Err("相邻两段方向不能相同，请选择其他方向段");
        }
    }
    if segs.len() >= 8 {
        return Err("单条手势轨迹最多支持 8 段方向");
    }
    Ok(format!("{prefix}{bare}-{token}"))
}

/// 手势编辑器：退格删除最后一段方向（保留前缀）
fn pop_gesture_direction(current: &str) -> String {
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
fn detect_gesture_conflicts(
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
    let is_dir_track = !matches!(bare.as_str(), "WHEELUP" | "WHEELDOWN" | "CLICK");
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
        } else if is_dir_track && !matches!(obare.as_str(), "WHEELUP" | "WHEELDOWN" | "CLICK") {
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

/// 确保目标手势编码对应的 triggerState 在提交 Profile 时已开启（不再处于 disabled）
fn ensure_trigger_enabled_for_code(trigger_states: &Value, code: &str) -> Value {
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

/// 键盘映射目标值可读展示文本（支持 #39/#40 反查布局与工作区名）
fn format_remap_target_summary(
    rule: &Value,
    domains: &std::collections::HashMap<String, Value>,
) -> String {
    let ttype = rule
        .get("targetType")
        .and_then(Value::as_str)
        .unwrap_or("key");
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
                let resolved = resolve_builtin_param_display(domains, idx, param);
                if resolved.is_empty() {
                    lbl.to_string()
                } else {
                    format!("{lbl} ({resolved})")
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

/// 将内置分屏模板英文原名映射为直观中文标签（保留用户自定义名称），大幅降低认知负担
pub(super) fn friendly_snap_layout_name(raw_name: &str, zone_count: usize) -> String {
    match raw_name.trim().to_ascii_lowercase().as_str() {
        "priority grid" => "主次三栏".to_string(),
        "columns" => {
            if zone_count == 2 {
                "左右双列".to_string()
            } else if zone_count == 3 {
                "等宽三列".to_string()
            } else {
                format!("{zone_count} 列纵排")
            }
        }
        "rows" => "上下横排".to_string(),
        "grid" => "均匀网格".to_string(),
        "focus" => "聚焦居中".to_string(),
        _ => raw_name.trim().to_string(),
    }
}

/// 生成人类可读的屏幕/桌面生效范围摘要（彻底隐藏底层 `DISPLAY#...#{GUID}` 硬件长串与 `template_*` ID）
fn friendly_wm_scope_summary(
    monitors: &[Value],
    sel_mon_id: &str,
    vdesktops: &[Value],
    sel_vd_id: &str,
    per_vd_enabled: bool,
) -> String {
    let mon_label = monitors
        .iter()
        .find(|m| m.get("id").and_then(Value::as_str) == Some(sel_mon_id))
        .or_else(|| monitors.first())
        .map(|m| {
            let name = m.get("name").and_then(Value::as_str).unwrap_or("主显示器");
            let prim = m.get("isPrimary").and_then(Value::as_bool).unwrap_or(false);
            let mw = m.get("width").and_then(Value::as_u64).unwrap_or(0);
            let mh = m.get("height").and_then(Value::as_u64).unwrap_or(0);
            let tag = if prim { " 主屏" } else { "" };
            if mw > 0 && mh > 0 {
                format!("{name}{tag} ({mw}×{mh})")
            } else {
                format!("{name}{tag}")
            }
        })
        .unwrap_or_else(|| "主显示器".to_string());

    if per_vd_enabled && !vdesktops.is_empty() {
        let vd_label = vdesktops
            .iter()
            .enumerate()
            .find(|(_, d)| d.get("id").and_then(Value::as_str) == Some(sel_vd_id))
            .or_else(|| vdesktops.iter().enumerate().next())
            .map(|(vi, d)| {
                d.get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .unwrap_or_else(|| format!("桌面 {}", vi + 1))
            })
            .unwrap_or_else(|| "当前桌面".to_string());
        format!("{mon_label} · {vd_label}")
    } else {
        mon_label
    }
}

/// 渲染 56×34 真实几何比例微型分屏缩略图（让用户一眼看懂每个布局形态，零英文术语猜谜成本）
fn render_mini_snap_thumbnail(
    lay: &SnapLayoutModel,
    active: bool,
    pal: GpuiPalette,
) -> Div {
    let tw = 62.0f32;
    let th = 36.0f32;
    let zone_bg = if active {
        pal.accent_soft
    } else if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.08)
    } else {
        hex_alpha(0x18181B, 0x0D)
    };
    let zone_bd = if active {
        pal.accent_border
    } else {
        pal.border_subtle
    };
    div()
        .relative()
        .w(px(tw))
        .h(px(th))
        .rounded(px(5.0))
        .bg(if pal.dark {
            hsla(0.0, 0.0, 0.0, 0.28)
        } else {
            hex_alpha(0x18181B, 0x06)
        })
        .border_1()
        .border_color(if active { pal.accent_border } else { pal.border_hairline })
        .overflow_hidden()
        .children(lay.zones.iter().map(|z| {
            let gap = 1.6f32;
            let x = (z.x_pct * tw + gap).max(1.5);
            let y = (z.y_pct * th + gap).max(1.5);
            let w = (z.w_pct * tw - gap * 2.0).max(5.0);
            let h = (z.h_pct * th - gap * 2.0).max(5.0);
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .rounded(px(2.5))
                .bg(zone_bg)
                .border_1()
                .border_color(zone_bd)
        }))
}

/// 构造标准均匀网格布局 JSON（用于 SnapZones 新建网格布局）
fn build_grid_layout_json(id: String, name: String, rows: usize, cols: usize) -> Value {
    let r = rows.clamp(1, 6);
    let c = cols.clamp(1, 6);
    let r_base = (1000.0 / r as f64).floor() / 10.0;
    let mut row_pcts = vec![r_base; r];
    if let Some(last) = row_pcts.last_mut() {
        let sum_prev: f64 = r_base * (r - 1) as f64;
        *last = ((100.0 - sum_prev) * 10.0).round() / 10.0;
    }
    let c_base = (1000.0 / c as f64).floor() / 10.0;
    let mut col_pcts = vec![c_base; c];
    if let Some(last) = col_pcts.last_mut() {
        let sum_prev: f64 = c_base * (c - 1) as f64;
        *last = ((100.0 - sum_prev) * 10.0).round() / 10.0;
    }
    let mut cell_map: Vec<Vec<usize>> = Vec::with_capacity(r);
    let mut idx = 0usize;
    for _ in 0..r {
        let mut row = Vec::with_capacity(c);
        for _ in 0..c {
            row.push(idx);
            idx += 1;
        }
        cell_map.push(row);
    }
    json!({
        "id": id,
        "name": name,
        "type": "grid",
        "builtin": false,
        "templateKind": "grid",
        "zoneCount": r * c,
        "showSpacing": true,
        "gap": 16,
        "highlightDistance": 20,
        "rows": r,
        "columns": c,
        "rowPercents": row_pcts,
        "colPercents": col_pcts,
        "cellMap": cell_map,
    })
}

/// 同步一次后端文本值到非受控输入（仅当后端值变化且用户尚未手改时回刷）
fn sync_input_from_backend(
    map: &mut std::collections::HashMap<String, String>,
    key: &str,
    backend_val: &str,
    input: &gpui_kit::Entity<gpui_kit::component::input::InputState>,
    window: &mut Window,
    cx: &mut Context<SettingsAppView>,
) {
    let prev = map.get(key).map(String::as_str).unwrap_or("");
    if prev != backend_val {
        let cur = input.read(cx).value().to_string();
        if cur == prev || (prev.is_empty() && cur.is_empty()) {
            let owned = backend_val.to_string();
            input.update(cx, |s, cx| s.set_value(owned, window, cx));
        }
        map.insert(key.to_string(), backend_val.to_string());
    }
}

/// 从 `ui_values["wm_monitors"]` 提取显示器列表
fn extract_wm_monitors(ui_values: &std::collections::HashMap<String, Value>) -> Vec<Value> {
    ui_values
        .get("wm_monitors")
        .and_then(|v| {
            v.as_array()
                .or_else(|| v.get("monitors").and_then(Value::as_array))
        })
        .cloned()
        .unwrap_or_default()
}

/// 从 `ui_values["wm_vdesktops"]` 提取虚拟桌面列表
fn extract_wm_vdesktops(ui_values: &std::collections::HashMap<String, Value>) -> Vec<Value> {
    ui_values
        .get("wm_vdesktops")
        .and_then(|v| {
            v.as_array()
                .or_else(|| v.get("desktops").and_then(Value::as_array))
        })
        .cloned()
        .unwrap_or_default()
}

impl SettingsAppView {
    /// 消费控制页私有异步回包队列、窗口拾取结果与内联录键结果
    fn drain_control_async_queue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 1. 消费 CONTROL_ASYNC_QUEUE
        let items: Vec<(String, Value)> = CONTROL_ASYNC_QUEUE
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .map(|mut g| g.drain(..).collect())
            .unwrap_or_default();

        for (tag, val) in items {
            if tag == "srch_browse_excl" {
                let raw_path = val
                    .as_str()
                    .or_else(|| val.get("path").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(p) = raw_path {
                    let norm = normalize_windows_path(&p);
                    if !norm.is_empty() {
                        let existing: Vec<String> = self
                            .domains
                            .get("search")
                            .and_then(|v| {
                                v.get("customExcludedPaths")
                                    .or_else(|| v.pointer("/uiPreferences/customExcludedPaths"))
                                    .or_else(|| v.get("excludedPaths"))
                            })
                            .and_then(Value::as_array)
                            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                            .unwrap_or_default();
                        let (next, added, dup, capped) =
                            merge_excluded_paths(&existing, &[norm.clone()], MAX_CUSTOM_EXCLUDED_PATHS);
                        if added > 0 {
                            let dom = self.domains.entry("search".into()).or_insert_with(|| json!({}));
                            write_dotted_value(dom, "customExcludedPaths", json!(next));
                            self.invoke_host_action_and_refresh(
                                "search.saveSettings",
                                json!({ "customExcludedPaths": next }),
                                format!("已添加排除索引目录：{norm}"),
                                "search",
                                cx,
                            );
                        } else if capped {
                            self.toast_text = Some((
                                format!("最多仅支持配置 {MAX_CUSTOM_EXCLUDED_PATHS} 个自定义排除目录"),
                                true,
                            ));
                        } else if dup > 0 {
                            self.toast_text = Some((format!("该目录已在排除列表中：{norm}"), false));
                        }
                    }
                }
            } else if tag == "dlg_browse_fav" {
                let raw_path = val
                    .as_str()
                    .or_else(|| val.get("path").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(p) = raw_path {
                    let norm = normalize_windows_path(&p);
                    let owned = norm.clone();
                    if let Some(inp) = self.try_lazy_input(super::LazyInputSlot::DlgFavPath).cloned() {
                        inp.update(cx, |s, cx| s.set_value(owned, window, cx));
                    }
                    self.toast_text = Some((
                        format!("已选择目录：{norm}，点击「添加收藏目录」即可保存"),
                        false,
                    ));
                }
            } else if tag == "wm_import_pt" {
                let count = val.get("importedCount").and_then(Value::as_u64).unwrap_or(0);
                if let Some(incoming) = val.get("layouts").and_then(Value::as_array) {
                    if !incoming.is_empty() {
                        let mut merged: Vec<Value> = self
                            .domains
                            .get("window_manager")
                            .and_then(extract_snap_layouts_array)
                            .cloned()
                            .unwrap_or_default();
                        for lay in incoming {
                            let lid = lay.get("id").and_then(Value::as_str).unwrap_or("");
                            if let Some(pos) = merged
                                .iter()
                                .position(|x| x.get("id").and_then(Value::as_str) == Some(lid))
                            {
                                merged[pos] = lay.clone();
                            } else {
                                merged.push(lay.clone());
                            }
                        }
                        let dom = self
                            .domains
                            .entry("window_manager".into())
                            .or_insert_with(|| json!({}));
                        write_dotted_value(dom, "settings.snapZones.layouts", json!(merged));
                        self.invoke_host_action_and_refresh(
                            "windowManager.updateSettings",
                            json!({ "settings": { "snapZones": { "layouts": merged } } }),
                            format!("已从 PowerToys FancyZones 导入 {count} 套分屏布局"),
                            "window_manager",
                            cx,
                        );
                    } else {
                        self.toast_text = Some((
                            "本机未检测到 PowerToys FancyZones 自定义布局".into(),
                            false,
                        ));
                    }
                } else {
                    self.toast_text = Some((
                        if count > 0 {
                            format!("已从 PowerToys FancyZones 导入 {count} 套分屏布局")
                        } else {
                            "本机未检测到 PowerToys FancyZones 自定义布局".to_string()
                        },
                        false,
                    ));
                    self.fetch_domain_for_page("window_manager", cx);
                }
            } else if tag == "wm_clean_stale" {
                let removed = val.get("removedCount").and_then(Value::as_u64).unwrap_or(0);
                self.toast_text = Some((format!("已清理 {removed} 条过期屏幕/虚拟桌面绑定"), false));
                self.fetch_domain_for_page("window_manager", cx);
            } else if tag == "wm_create_shortcut" {
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    let sp = val
                        .get("shortcutPath")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    self.toast_text = Some((
                        if sp.is_empty() {
                            "已在桌面创建工作区快捷方式".to_string()
                        } else {
                            format!("已创建桌面快捷方式：{sp}")
                        },
                        false,
                    ));
                } else {
                    let err = val
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("创建桌面快捷方式失败");
                    self.toast_text = Some((friendly_backend_error(err), true));
                }
            } else if tag == "wm_runtime_stats_full" {
                self.wm_running = val.get("running").and_then(Value::as_bool).unwrap_or(self.wm_running);
                self.wm_pid = val.get("pid").and_then(Value::as_i64).unwrap_or(self.wm_pid);
                if let Some(wb) = val.get("workingSetBytes").and_then(Value::as_f64) {
                    self.wm_ram_mb = wb / 1_048_576.0;
                }
                self.ui_values.insert("wm_runtime_stats".into(), val);
            } else if let Some(ws_id) = tag.strip_prefix("wm_browse_exe:") {
                let accepted = val.get("accepted").and_then(Value::as_bool).unwrap_or(false);
                let exe_path = val
                    .get("exePath")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if accepted && !exe_path.is_empty() {
                    let app_name = val
                        .get("appName")
                        .or_else(|| val.get("processName"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("应用程序");
                    let proc_name = val.get("processName").and_then(Value::as_str).unwrap_or("");
                    let args = val.get("args").and_then(Value::as_str).unwrap_or("");
                    let proj = val.get("projectPath").and_then(Value::as_str).unwrap_or("");
                    let title_hint = val
                        .get("titleHint")
                        .and_then(Value::as_str)
                        .unwrap_or(app_name);
                    let unix_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    let entry = json!({
                        "id": format!("entry-{unix_ms}"),
                        "entryKind": "app",
                        "appName": app_name,
                        "exePath": exe_path,
                        "processName": proc_name,
                        "args": args,
                        "projectPath": proj,
                        "titleHint": title_hint,
                        "monitorId": "primary",
                        "monitorIndex": 0,
                        "runAsAdmin": false,
                        "alwaysOnTop": false,
                    });
                    self.append_entry_to_workspace(ws_id, entry, format!("已添加应用「{app_name}」到工作区"), cx);
                }
            } else if let Some(ws_id) = tag.strip_prefix("wm_browse_folder:") {
                let accepted = val.get("accepted").and_then(Value::as_bool).unwrap_or(false);
                let proj_path = val
                    .get("projectPath")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if accepted && !proj_path.is_empty() {
                    let app_name = val
                        .get("appName")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(proj_path);
                    let exe_path = val
                        .get("exePath")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("explorer.exe");
                    let args = val
                        .get("args")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .unwrap_or_else(|| format!("\"{proj_path}\""));
                    let unix_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    let entry = json!({
                        "id": format!("folder-{unix_ms}"),
                        "entryKind": "folder",
                        "appName": app_name,
                        "exePath": exe_path,
                        "processName": "explorer.exe",
                        "args": args,
                        "projectPath": proj_path,
                        "titleHint": app_name,
                        "monitorId": "primary",
                        "monitorIndex": 0,
                        "runAsAdmin": false,
                        "alwaysOnTop": false,
                    });
                    self.append_entry_to_workspace(ws_id, entry, format!("已添加文件夹「{app_name}」到工作区"), cx);
                }
            }
        }

        // 2. 消费通用窗口拾取器 / 原生屏幕准星抓窗返回结果 (`picked_app:<target_tag>`)
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:gesture_scope") {
            let meta = self.ui_values.remove("picked_app_meta:gesture_scope");
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() && !super::settings_modals::is_tools3000_suite_process(&norm) {
                self.gesture_add_scope_open = true;
                let meta_title = meta
                    .as_ref()
                    .and_then(|m| m.get("title").and_then(Value::as_str))
                    .unwrap_or("");
                let friendly = super::settings_modals::friendly_app_label_for_window(&norm, meta_title);
                let proc_inp = self.get_or_create_input(
                    "gst-scope-proc",
                    "目标进程名（如 chrome.exe / code.exe）",
                    window,
                    cx,
                );
                let name_inp = self.get_or_create_input(
                    "gst-scope-name",
                    "显示名称（如 Google Chrome，可选）",
                    window,
                    cx,
                );
                let cls_inp = self.get_or_create_input(
                    "gst-scope-winclass",
                    "可选窗口类名（如 CabinetWClass，留空则匹配该进程全部窗口）",
                    window,
                    cx,
                );
                let v_proc = norm.clone();
                proc_inp.update(cx, |s, cx| s.set_value(v_proc, window, cx));
                let v_name = friendly.clone();
                name_inp.update(cx, |s, cx| s.set_value(v_name, window, cx));
                cls_inp.update(cx, |s, cx| s.set_value("", window, cx));
                self.toast_text = Some((format!("已锁定目标应用：{friendly} ({norm})，点击「保存并切换」生效"), false));
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:wm_snap_excl") {
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() {
                let mut cur: Vec<String> = self
                    .domains
                    .get("window_manager")
                    .and_then(|d| {
                        d.pointer("/settings/snapZones/excludedApps")
                            .or_else(|| d.pointer("/snapZones/excludedApps"))
                    })
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();
                if !cur.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                    cur.push(norm.clone());
                }
                let dom = self.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                write_dotted_value(dom, "settings.snapZones.excludedApps", json!(cur));
                self.invoke_host_action_and_refresh(
                    "windowManager.updateSettings",
                    json!({ "settings": { "snapZones": { "excludedApps": cur } } }),
                    format!("已将 {norm} 加入 SnapZones 排除名单"),
                    "window_manager",
                    cx,
                );
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:wm_altdrag_excl") {
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() {
                let mut cur: Vec<String> = self
                    .domains
                    .get("window_manager")
                    .and_then(|d| {
                        d.pointer("/settings/altDrag/excludedApps")
                            .or_else(|| d.pointer("/altDrag/excludedApps"))
                    })
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();
                if !cur.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                    cur.push(norm.clone());
                }
                let dom = self.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                write_dotted_value(dom, "settings.altDrag.excludedApps", json!(cur));
                self.invoke_host_action_and_refresh(
                    "windowManager.updateSettings",
                    json!({ "settings": { "altDrag": { "excludedApps": cur } } }),
                    format!("已将 {norm} 加入 Alt 拖拽排除名单"),
                    "window_manager",
                    cx,
                );
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:rm_profile") {
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() {
                self.rm_add_profile_open = true;
                if let Some(inp) = self.text_inputs.get("rm-add-prof-proc").cloned() {
                    let v = norm.clone();
                    inp.update(cx, |s, cx| s.set_value(v, window, cx));
                }
                if let Some(ninp) = self.text_inputs.get("rm-add-prof-name").cloned() {
                    if ninp.read(cx).value().trim().is_empty() {
                        let v = norm.clone();
                        ninp.update(cx, |s, cx| s.set_value(v, window, cx));
                    }
                }
                self.toast_text = Some((format!("已拾取进程：{norm}"), false));
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:rm_excl") {
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() {
                let mut cur: Vec<String> = self
                    .domains
                    .get("keyboard_remapper")
                    .and_then(|d| d.get("excludedApps"))
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();
                if !cur.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                    cur.push(norm.clone());
                }
                self.invoke_host_action_and_refresh(
                    "keyboardRemapper.updateSettings",
                    json!({ "excludedApps": cur }),
                    format!("已将 {norm} 加入键盘映射排除名单"),
                    "keyboard_remapper",
                    cx,
                );
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:dlg_blacklist") {
            let _ = self.ui_values.remove("picked_app_meta:dlg_blacklist");
            let parsed = parse_multi_process_names(&proc_raw);
            if !parsed.is_empty() {
                let mut next = self.dialog_blacklist.clone();
                let mut added: Vec<String> = Vec::new();
                for p in parsed {
                    if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                        next.push(p.clone());
                        added.push(p);
                    }
                }
                if added.is_empty() {
                    self.toast_text = Some(("所选进程已在对话框黑名单中".into(), false));
                } else {
                    self.dialog_blacklist = next.clone();
                    let label = added.join("、");
                    self.invoke_host_action_and_refresh(
                        "dialog.setBlacklist",
                        json!({ "blacklist": next }),
                        format!("已将 {label} 加入对话框黑名单"),
                        "dialog_enhancer",
                        cx,
                    );
                }
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:remote_dual") {
            let meta = self.ui_values.remove("picked_app_meta:remote_dual");
            let raw_proc = meta
                .as_ref()
                .and_then(|m| m.get("processName").and_then(Value::as_str))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(proc_raw.as_str());
            let norm_proc = normalize_remote_process_name(raw_proc);
            let win_cls = meta
                .as_ref()
                .and_then(|m| {
                    m.get("windowClass")
                        .or_else(|| m.get("className"))
                        .and_then(Value::as_str)
                })
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);

            let rdom = self.domains.get("remote");
            let raw_procs: Vec<String> = rdom
                .and_then(|v| v.get("targetProcesses"))
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            let mut next_procs: Vec<String> = if raw_procs.is_empty() {
                DEFAULT_REMOTE_PROCESSES.iter().map(|s| (*s).to_string()).collect()
            } else {
                raw_procs
            };
            let raw_classes: Vec<String> = rdom
                .and_then(|v| v.get("targetClasses"))
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            let mut next_classes: Vec<String> = if raw_classes.is_empty() {
                DEFAULT_REMOTE_CLASSES.iter().map(|s| (*s).to_string()).collect()
            } else {
                raw_classes
            };

            let mut proc_added = false;
            if !norm_proc.is_empty()
                && !next_procs.iter().any(|x| x.eq_ignore_ascii_case(&norm_proc))
            {
                next_procs.push(norm_proc.clone());
                proc_added = true;
            }
            let mut cls_added = false;
            if let Some(ref cls) = win_cls {
                if !next_classes.iter().any(|x| x.eq_ignore_ascii_case(cls)) {
                    next_classes.push(cls.clone());
                    cls_added = true;
                }
            }

            if proc_added || cls_added {
                let mut patch = serde_json::Map::new();
                let dom = self.domains.entry("remote".into()).or_insert_with(|| json!({}));
                if proc_added {
                    write_dotted_value(dom, "targetProcesses", json!(next_procs));
                    patch.insert("targetProcesses".into(), json!(next_procs));
                }
                if cls_added {
                    write_dotted_value(dom, "targetClasses", json!(next_classes));
                    patch.insert("targetClasses".into(), json!(next_classes));
                }
                let toast_msg = match (proc_added, cls_added, win_cls.as_deref()) {
                    (true, true, Some(cls)) => {
                        format!("已双采远控窗口并加入白名单：进程 {norm_proc} + 窗口类名 {cls}")
                    }
                    (true, false, Some(cls)) => {
                        format!("已添加远控进程 {norm_proc}（窗口类名 {cls} 已在白名单中）")
                    }
                    (false, true, Some(cls)) => {
                        format!("已添加远控窗口类名 {cls}（进程 {norm_proc} 已在白名单中）")
                    }
                    (true, false, None) => {
                        format!("已采集并添加远控进程：{norm_proc}")
                    }
                    _ => "已更新远控白名单".to_string(),
                };
                self.invoke_host_action_and_refresh(
                    "remote.updateSettings",
                    Value::Object(patch),
                    toast_msg,
                    "remote_boost",
                    cx,
                );
            } else if !norm_proc.is_empty() {
                let msg = if let Some(cls) = win_cls {
                    format!("已识别远控窗口：进程 {norm_proc} 与窗口类名 {cls} 均已在受管名单中")
                } else {
                    format!("进程 {norm_proc} 已在受管远控名单中")
                };
                self.toast_text = Some((msg, false));
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:remote_proc") {
            let _ = self.ui_values.remove("picked_app_meta:remote_proc");
            let norm_proc = normalize_remote_process_name(&proc_raw);
            if !norm_proc.is_empty() {
                let raw_procs: Vec<String> = self
                    .domains
                    .get("remote")
                    .and_then(|v| v.get("targetProcesses"))
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default();
                let mut next_procs: Vec<String> = if raw_procs.is_empty() {
                    DEFAULT_REMOTE_PROCESSES.iter().map(|s| (*s).to_string()).collect()
                } else {
                    raw_procs
                };
                if next_procs.iter().any(|x| x.eq_ignore_ascii_case(&norm_proc)) {
                    self.toast_text = Some((format!("进程 {norm_proc} 已在受管远控名单中"), false));
                } else {
                    next_procs.push(norm_proc.clone());
                    let dom = self.domains.entry("remote".into()).or_insert_with(|| json!({}));
                    write_dotted_value(dom, "targetProcesses", json!(next_procs));
                    self.invoke_host_action_and_refresh(
                        "remote.updateSettings",
                        json!({ "targetProcesses": next_procs }),
                        format!("已添加远控客户端进程：{norm_proc}"),
                        "remote_boost",
                        cx,
                    );
                }
            }
        }

        // 3. 消费通用内联录键器返回结果 (`recorded_hk:<target>`)
        if let Some(combo) = self.ui_strings.remove("recorded_hk:gst-hotkey") {
            if let Some(inp) = self.text_inputs.get("gst-edit-keystroke").cloned() {
                inp.update(cx, |s, cx| s.set_value(combo, window, cx));
            }
        }
        if let Some(combo) = self.ui_strings.remove("recorded_hk:hc-hotkey") {
            if let Some(inp) = self.try_lazy_input(super::LazyInputSlot::HotcornerKeystroke).cloned() {
                inp.update(cx, |s, cx| s.set_value(combo, window, cx));
            }
        }
        if let Some(combo) = self.ui_strings.remove("recorded_hk:rm-from") {
            if let Some(inp) = self.try_lazy_input(super::LazyInputSlot::RmFromKey).cloned() {
                inp.update(cx, |s, cx| s.set_value(combo, window, cx));
            }
        }
        if let Some(combo) = self.ui_strings.remove("recorded_hk:rm-to") {
            if let Some(inp) = self.try_lazy_input(super::LazyInputSlot::RmToVal).cloned() {
                inp.update(cx, |s, cx| s.set_value(combo, window, cx));
            }
        }
        if let Some(combo) = self.ui_strings.remove("recorded_hk:rm-pt") {
            if let Some(inp) = self.text_inputs.get("rm-passthrough-input").cloned() {
                inp.update(cx, |s, cx| s.set_value(combo, window, cx));
            }
        }
        let wm_hk_keys: Vec<(String, String)> = self
            .ui_strings
            .iter()
            .filter_map(|(k, v)| {
                k.strip_prefix("recorded_hk:wm-hk:")
                    .map(|hk_field| (k.clone(), format!("{hk_field}|{v}")))
            })
            .collect();
        for (full_key, packed) in wm_hk_keys {
            self.ui_strings.remove(&full_key);
            if let Some((hk_field, combo)) = packed.split_once('|') {
                self.save_wm_hotkey_field(hk_field, combo, cx);
            }
        }
    }

    fn append_entry_to_workspace(
        &mut self,
        ws_id: &str,
        entry: Value,
        toast_msg: String,
        cx: &mut Context<Self>,
    ) {
        let mut items: Vec<Value> = self
            .domains
            .get("window_manager")
            .and_then(|d| {
                d.pointer("/settings/workspaces/items")
                    .or_else(|| d.pointer("/settings/workspaces/list"))
            })
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if let Some(ws) = items
            .iter_mut()
            .find(|w| w.get("id").and_then(Value::as_str) == Some(ws_id))
        {
            let mut apps = ws
                .get("apps")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            apps.push(entry);
            if let Some(obj) = ws.as_object_mut() {
                obj.insert("apps".into(), json!(apps));
            }
            let dom = self
                .domains
                .entry("window_manager".into())
                .or_insert_with(|| json!({}));
            write_dotted_value(dom, "settings.workspaces.items", json!(items));
            self.invoke_host_action_and_refresh(
                "windowManager.updateSettings",
                json!({ "settings": { "workspaces": { "items": items } } }),
                toast_msg,
                "window_manager",
                cx,
            );
        }
    }

    pub(super) fn save_wm_hotkey_field(&mut self, hk_field: &str, combo: &str, cx: &mut Context<Self>) {
        if hk_field == "sameAppHotkey" {
            let dom = self
                .domains
                .entry("window_manager".into())
                .or_insert_with(|| json!({}));
            write_dotted_value(dom, "settings.quickSwitch.sameAppHotkey", json!(combo));
            self.invoke_host_action_and_refresh(
                "windowManager.updateSettings",
                json!({ "settings": { "quickSwitch": { "sameAppHotkey": combo } } }),
                if combo.is_empty() {
                    "已清空同应用速切热键".to_string()
                } else {
                    format!("已更新同应用速切热键：{combo}")
                },
                "window_manager",
                cx,
            );
            return;
        }
        if hk_field == "openWorkspaceHub" {
            let dom = self
                .domains
                .entry("window_manager".into())
                .or_insert_with(|| json!({}));
            write_dotted_value(dom, "settings.hotkeys.openWorkspaceHub", json!(combo));
            self.invoke_host_action_and_refresh(
                "hotkey.rebind",
                json!({ "name": "WindowKit: Open Workspace Hub", "hotkey": combo }),
                if combo.is_empty() {
                    "已清空工作区中枢热键".to_string()
                } else {
                    format!("已绑定工作区中枢热键：{combo}")
                },
                "window_manager",
                cx,
            );
            return;
        }
        let mut hk_obj = self
            .domains
            .get("window_manager")
            .and_then(|d| d.pointer("/settings/hotkeys"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        hk_obj.insert(hk_field.to_string(), json!(combo));
        let dom = self
            .domains
            .entry("window_manager".into())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, "settings.hotkeys", Value::Object(hk_obj.clone()));
        self.invoke_host_action_and_refresh(
            "windowManager.updateSettings",
            json!({ "settings": { "hotkeys": hk_obj } }),
            if combo.is_empty() {
                "已清空该窗口管理热键".to_string()
            } else {
                format!("已更新窗口管理热键：{combo}")
            },
            "window_manager",
            cx,
        );
    }

    /// 通用 51 项内置命令选择器（5 分类 + 实时中英/拼音搜索 + #39 布局 / #40 工作区联动）
    #[allow(clippy::too_many_arguments)]
    /// 返回当前实际可用的非废弃内置命令总数（过滤已下线历史编号，永不虚标）
    fn active_builtin_command_count() -> usize {
        BUILTIN_COMMANDS.iter().filter(|c| !c.deprecated).count()
    }

    /// 按内置命令所属分组映射官方 Lucide 矢量图标名
    fn builtin_command_group_icon(group: BuiltinCmdGroup) -> &'static str {
        match group {
            BuiltinCmdGroup::Window => "app-window",
            BuiltinCmdGroup::WindowKit => "layout-grid",
            BuiltinCmdGroup::Tools => "sparkles",
            BuiltinCmdGroup::Media => "volume-2",
            BuiltinCmdGroup::System => "monitor",
        }
    }

    /// 按具体内置命令语义精准映射官方 Lucide 矢量图标名（彻底告别误导性的固定闪电图标）
    fn builtin_command_icon(index: usize) -> &'static str {
        match index {
            0 | 1 => "x",
            2 => "maximize-2",
            3 | 4 => "minimize-2",
            5 | 25 | 26 => "monitor",
            7 => "layers",
            8 => "lock",
            9 => "pause",
            10 => "camera",
            11 => "video",
            12 => "undo-2",
            13 | 18 => "pin",
            14 => "eye",
            15 => "globe",
            16 => "search",
            19 | 20 | 21 => "music",
            22 | 23 | 44 | 45 => "volume-2",
            24 | 46 => "volume-x",
            27 | 28 => "keyboard",
            29 | 30 => "sun",
            31 => "sparkles",
            32..=43 => "layout-grid",
            47 => "app-window",
            48 => "arrow-up",
            49 => "arrow-down",
            50 => "shield",
            other => BUILTIN_COMMANDS
                .get(other)
                .map(|c| Self::builtin_command_group_icon(c.group))
                .unwrap_or("sparkles"),
        }
    }

    fn render_builtin_command_picker(
        &mut self,
        prefix: &'static str,
        selected_idx: i64,
        param_input: Option<&gpui_kit::Entity<gpui_kit::component::input::InputState>>,
        target_cmd_input: Option<&gpui_kit::Entity<gpui_kit::component::input::InputState>>,
        auto_fill_name_input: Option<&gpui_kit::Entity<gpui_kit::component::input::InputState>>,
        auto_clear_desc_input: Option<&gpui_kit::Entity<gpui_kit::component::input::InputState>>,
        on_pick_direct: Option<Box<dyn Fn(&mut Self, usize, &'static str, &mut Window, &mut Context<Self>) + 'static>>,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let total_active = Self::active_builtin_command_count();
        let search_key = format!("{prefix}-bcmd-search");
        let group_key = format!("{prefix}_bcmd_group");
        let search_inp = self.get_or_create_input(
            &search_key,
            "搜索内置功能（如 截图 / 锁屏 / 音量 / 下一曲 / 分屏）...",
            window,
            cx,
        );
        let query = search_inp.read(cx).value().to_string();
        let cur_group_str = self
            .ui_strings
            .get(&group_key)
            .cloned()
            .unwrap_or_else(|| "all".to_string());
        let group_opt = match cur_group_str.as_str() {
            "window" => Some(BuiltinCmdGroup::Window),
            "window_kit" => Some(BuiltinCmdGroup::WindowKit),
            "tools" => Some(BuiltinCmdGroup::Tools),
            "media" => Some(BuiltinCmdGroup::Media),
            "system" => Some(BuiltinCmdGroup::System),
            _ => None,
        };
        let filtered = filter_builtin_commands(&query, group_opt);

        let all_bcmd_label = format!("全部 ({total_active})");
        let group_tabs: &[(&'static str, &str)] = &[
            ("all", all_bcmd_label.as_str()),
            ("window", "窗口与标签"),
            ("window_kit", "窗口管理"),
            ("tools", "效率工具"),
            ("media", "媒体音量"),
            ("system", "系统桌面"),
        ];

        let direct_cb = on_pick_direct.map(std::rc::Rc::new);

        // 布局列表 / 工作区列表（用于自动联动选择 param）
        let snap_layouts: Vec<(String, String)> = self
            .domains
            .get("window_manager")
            .and_then(extract_snap_layouts_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|l| {
                        let id = l.get("id").and_then(Value::as_str)?.trim();
                        if id.is_empty() || id == "template_none" {
                            return None;
                        }
                        let name = l
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or(id)
                            .to_string();
                        Some((id.to_string(), name))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let workspaces_list: Vec<(String, String)> = self
            .domains
            .get("window_manager")
            .and_then(|d| {
                d.pointer("/settings/workspaces/items")
                    .or_else(|| d.pointer("/settings/workspaces/list"))
            })
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|w| {
                        let id = w.get("id").and_then(Value::as_str)?.trim();
                        if id.is_empty() {
                            return None;
                        }
                        let name = w
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("未命名工作区")
                            .to_string();
                        Some((id.to_string(), name))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let cur_param_val = param_input
            .map(|p| p.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let open_flag_key = format!("{prefix}_bcmd_picker_open");
        let is_picker_open = self.ui_flags.get(&open_flag_key).copied().unwrap_or(false)
            || !query.trim().is_empty();
        let selected_spec = if selected_idx >= 0 {
            BUILTIN_COMMANDS.get(selected_idx as usize)
        } else {
            None
        };
        let selected_cmd_label = selected_spec
            .map(|c| c.label_zh)
            .or_else(|| {
                if selected_idx >= 0 {
                    let lbl = catalog_builtin_command_label(selected_idx as usize, true);
                    if lbl.is_empty() { None } else { Some(lbl) }
                } else {
                    None
                }
            });
        let selected_icon = if selected_idx >= 0 {
            Self::builtin_command_icon(selected_idx as usize)
        } else {
            "sparkles"
        };
        let selected_group_label = selected_spec
            .map(|c| c.group.label(true))
            .unwrap_or("内置系统与效率能力");
        let open_key_btn = open_flag_key.clone();
        let close_key_grid = open_flag_key.clone();

        // 构造分组视图：看「全部」且未输入关键词时按 5 大分类分组呈现，清晰易扫读；
        // 选单分类或搜索时直接呈现紧凑结果矩阵
        let show_grouped_headers = group_opt.is_none() && query.trim().is_empty();
        let grouped_sections: Vec<(&'static str, &'static str, Vec<&'static tools3000_settings_model::BuiltinCmdSpec>)> =
            if show_grouped_headers {
                BUILTIN_CMD_GROUP_ORDER
                    .iter()
                    .filter_map(|g| {
                        let items: Vec<_> = filtered.iter().copied().filter(|c| c.group == *g).collect();
                        if items.is_empty() {
                            None
                        } else {
                            Some((g.label(true), Self::builtin_command_group_icon(*g), items))
                        }
                    })
                    .collect()
            } else {
                vec![("", "", filtered.clone())]
            };

        // 判定是否需要固定高度滚动视口（> 12 项或分组展示时定高 256px + 可视滚条；<= 12 项直接自适应零滚动）
        let need_scroll_box = filtered.len() > 12 || show_grouped_headers;

        let build_cmd_card = |cmd: &'static tools3000_settings_model::BuiltinCmdSpec,
                              t_inp: Option<gpui_kit::Entity<gpui_kit::component::input::InputState>>,
                              n_inp: Option<gpui_kit::Entity<gpui_kit::component::input::InputState>>,
                              d_inp: Option<gpui_kit::Entity<gpui_kit::component::input::InputState>>,
                              cb_opt: Option<std::rc::Rc<Box<dyn Fn(&mut Self, usize, &'static str, &mut Window, &mut Context<Self>)>>>,
                              ck: String,
                              s_clear: gpui_kit::Entity<gpui_kit::component::input::InputState>,
                              cx: &mut Context<Self>| {
            let cid = cmd.index;
            let clbl = cmd.label_zh;
            let cicon = Self::builtin_command_icon(cid);
            let active = selected_idx == cid as i64;
            let prev_sel = selected_idx;
            h_flex()
                .id(SharedString::from(format!("{prefix}-bcmd-{cid}")))
                .flex_1()
                .min_w_0()
                .h(px(34.0))
                .px(px(9.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(if active { pal.accent_border } else { pal.border_hairline })
                .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                .hover(move |s| {
                    s.bg(if active { pal.accent_soft } else { pal.wash })
                })
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(ti) = &t_inp {
                        ti.update(cx, |s, cx| s.set_value(cid.to_string(), window, cx));
                    }
                    if let Some(ni) = &n_inp {
                        ni.update(cx, |s, cx| s.set_value(clbl, window, cx));
                    }
                    // 切换至不同内置功能时自动清理残留的旧规则说明，避免出现“锁定屏幕 · 上一曲”错位
                    if cid as i64 != prev_sel {
                        if let Some(di) = &d_inp {
                            di.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                    }
                    if let Some(cb) = &cb_opt {
                        cb(this, cid, clbl, window, cx);
                    }
                    s_clear.update(cx, |s, cx| s.set_value("", window, cx));
                    this.ui_flags.insert(ck.clone(), false);
                    cx.notify();
                }))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(7.0))
                        .items_center()
                        .child(
                            lucide_svg(cicon, 13.5)
                                .flex_shrink_0()
                                .text_color(if active { pal.accent_text } else { pal.text_muted }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                .text_color(if active { pal.accent_text } else { pal.text_primary })
                                .child(clbl),
                        ),
                )
                .when(active, |r| {
                    r.child(
                        lucide_svg("check", 13.0)
                            .flex_shrink_0()
                            .text_color(pal.accent_text),
                    )
                })
        };

        // 将分组内容构建为 3 列紧凑行（每行显式 flex_shrink_0() 彻底消灭 Taffy 压缩截断！）
        let cols_per_row: usize = 3;
        let mut grid_blocks: Vec<AnyElement> = Vec::new();
        for (sec_title, sec_icon, items) in grouped_sections {
            let mut sec_col = v_flex().w_full().flex_shrink_0().gap(px(5.0));
            if !sec_title.is_empty() {
                sec_col = sec_col.child(
                    h_flex()
                        .flex_shrink_0()
                        .px(px(2.0))
                        .pt(px(2.0))
                        .gap(px(5.0))
                        .items_center()
                        .child(lucide_svg(sec_icon, 12.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_muted)
                                .child(format!("{sec_title} ({})", items.len())),
                        ),
                );
            }
            for chunk in items.chunks(cols_per_row) {
                let mut row = h_flex().w_full().flex_shrink_0().gap(px(6.0)).items_center();
                for &cmd in chunk {
                    row = row.child(build_cmd_card(
                        cmd,
                        target_cmd_input.cloned(),
                        auto_fill_name_input.cloned(),
                        auto_clear_desc_input.cloned(),
                        direct_cb.clone(),
                        close_key_grid.clone(),
                        search_inp.clone(),
                        cx,
                    ));
                }
                // 末行不足 3 列时补透明占位，保持等宽网格严格齐整
                for _ in chunk.len()..cols_per_row {
                    row = row.child(div().flex_1().min_w_0());
                }
                sec_col = sec_col.child(row);
            }
            grid_blocks.push(sec_col.into_any_element());
        }

        v_flex()
            .gap(px(8.0))
            // 1. 当前已选功能摘要卡（真实语义图标 + 所属分类说明，彻底移除固定闪电与 #编号）
            .child(
                h_flex()
                    .w_full()
                    .px(px(12.0))
                    .py(px(9.0))
                    .rounded(px(9.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(if selected_cmd_label.is_some() {
                        pal.accent_border
                    } else {
                        pal.border_subtle
                    })
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(9.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(30.0))
                                    .flex_shrink_0()
                                    .rounded(px(8.0))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg(selected_icon, 15.0).text_color(pal.accent_text)),
                            )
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
                                            .truncate()
                                            .child(selected_cmd_label.unwrap_or("请选择要执行的内置功能")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .truncate()
                                            .child(if selected_cmd_label.is_some() {
                                                format!("{selected_group_label} · 点击右侧可按分类或关键词快速更换")
                                            } else {
                                                format!("涵盖窗口控制、分屏工作区、截图 OCR、媒体音量与系统操作共 {total_active} 项")
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("{prefix}-bcmd-toggle")),
                            if is_picker_open { "收起列表" } else { "选择 / 更换功能" },
                            BTN_H_COMPACT,
                        )
                        .when(!is_picker_open, |b| b.outline())
                        .when(is_picker_open, |b| b.ghost())
                        .icon(t3k_btn_icon(if is_picker_open { "chevron-up" } else { "chevron-down" }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let cur = this.ui_flags.get(&open_key_btn).copied().unwrap_or(false);
                            this.ui_flags.insert(open_key_btn.clone(), !cur);
                            cx.notify();
                        })),
                    ),
            )
            // 2. 展开后的 3 列语义分组功能面板（定高 256px + 原生可视滚条 + flex_shrink_0，全部 49 项 100% 顺滑可达）
            .when(is_picker_open, |col| {
                col.child(
                    v_flex()
                        .p(px(10.0))
                        .rounded(px(10.0))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .gap(px(8.0))
                        .child(
                            v_flex()
                                .gap(px(7.0))
                                .child(Input::new(&search_inp).cleanable(true))
                                .child(
                                    h_flex().child(
                                        segmented_track(pal)
                                            .flex_wrap()
                                            .children(group_tabs.iter().map(|(gid, glbl)| {
                                                let active = cur_group_str == *gid;
                                                let gk = group_key.clone();
                                                let next_g = (*gid).to_string();
                                                segmented_item(
                                                    SharedString::from(format!("{prefix}-bg-{gid}")),
                                                    *glbl,
                                                    active,
                                                    23.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert(gk.clone(), next_g.clone());
                                                    cx.notify();
                                                }))
                                            })),
                                    ),
                                ),
                        )
                        .child(if filtered.is_empty() {
                            div()
                                .py(px(16.0))
                                .text_center()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child("未匹配到内置功能，请尝试其他中文、英文或拼音关键词")
                                .into_any_element()
                        } else if need_scroll_box {
                            // 严格遵循 GPUI 定高外壳 + size_full().overflow_y_scrollbar() 铁律，彻底杜绝截断与无滚条
                            div()
                                .w_full()
                                .h(px(256.0))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("{prefix}-bcmd-scroll")))
                                        .size_full()
                                        .overflow_y_scrollbar()
                                        .pr(px(12.0))
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .gap(px(10.0))
                                                .pb(px(4.0))
                                                .children(grid_blocks),
                                        ),
                                )
                                .into_any_element()
                        } else {
                            v_flex()
                                .w_full()
                                .gap(px(8.0))
                                .children(grid_blocks)
                                .into_any_element()
                        }),
                )
            })
            // 选中「应用指定分屏布局」自动联动展示真实 SnapZones 布局列表
            .when(selected_idx == 39 && param_input.is_some(), |col| {
                let p_inp = param_input.cloned().unwrap();
                col.child(
                    v_flex()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child("选择要应用的目标分屏布局"),
                        )
                        .child(if snap_layouts.is_empty() {
                            div()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child("尚未加载到分屏布局，请先在「窗口管理」页配置")
                                .into_any_element()
                        } else {
                            h_flex()
                                .gap(px(5.0))
                                .flex_wrap()
                                .children(snap_layouts.iter().enumerate().map(|(li, (lid, lname))| {
                                    let pi = p_inp.clone();
                                    let lid_v = lid.clone();
                                    let active = cur_param_val == *lid;
                                    selectable_chip(
                                        SharedString::from(format!("{prefix}-lay39-{li}")),
                                        lname.clone(),
                                        active,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |_, _, window, cx| {
                                        pi.update(cx, |s, cx| s.set_value(lid_v.clone(), window, cx));
                                        cx.notify();
                                    }))
                                }))
                                .into_any_element()
                        }),
                )
            })
            // 选中「启动指定工作区」自动联动展示真实 Workspaces 列表
            .when(selected_idx == 40 && param_input.is_some(), |col| {
                let p_inp = param_input.cloned().unwrap();
                col.child(
                    v_flex()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child("选择要启动的目标工作区"),
                        )
                        .child(if workspaces_list.is_empty() {
                            div()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child("当前暂无已保存的工作区，请先在「窗口管理 -> Workspaces」中创建或捕获")
                                .into_any_element()
                        } else {
                            h_flex()
                                .gap(px(5.0))
                                .flex_wrap()
                                .children(workspaces_list.iter().enumerate().map(|(wi, (wid, wname))| {
                                    let pi = p_inp.clone();
                                    let wid_v = wid.clone();
                                    let active = cur_param_val == *wid;
                                    selectable_chip(
                                        SharedString::from(format!("{prefix}-ws40-{wi}")),
                                        wname.clone(),
                                        active,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |_, _, window, cx| {
                                        pi.update(cx, |s, cx| s.set_value(wid_v.clone(), window, cx));
                                        cx.notify();
                                    }))
                                }))
                                .into_any_element()
                        }),
                )
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 全局快速搜索工作台 (search)
    //    Tab `service`: 5态架构诊断 + 双维度内存 + 安装MFT服务 + 可勾选驱动器 + 48条排除目录 + 4类全文扩展名管理
    //    Tab `integration`: 修复标准 MCP JSON + 3预设Tab + 允许根目录/排除路径策略 + Everything IPC 3态
    //    Tab `syntax`: 3大表全量语法与正则速查手册（含一键复制）
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_search_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        match self.active_sub_tab.as_str() {
            "general" | "" => {
                let st = &self.search_service_status;
                let running = st.get("running").and_then(Value::as_bool).unwrap_or(false);
                elevated_card(pal)
                    .p(px(16.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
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
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("全盘极速搜索 · 即刻体验"),
                                            )
                                            .child(if running {
                                                calm_dot_badge("索引服务在线", pal.success, pal)
                                            } else {
                                                calm_dot_badge("按需启动 · 0 MB 零驻留待机", pal.text_muted, pal)
                                            }),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "srch-gen-hero-desc",
                                            "毫秒检索全盘文件、中文拼音首字母、应用命令、浏览器书签与文档正文；点击右侧立即打开搜索窗口体验",
                                            12.0,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    ),
                            )
                            .child(
                                std_button("srch-gen-open-now", "立即呼出搜索窗口", BTN_H_STANDARD)
                                    .flex_shrink_0()
                                    .primary()
                                    .icon(t3k_btn_icon("search"))
                                    .on_click(|_, _, _| {
                                        push_host_command(HostUiCommand::ShowSearch {
                                            initial_query: None,
                                            folder_scope: None,
                                            is_toggle: false,
                                        });
                                    }),
                            ),
                    )
                    .into_any_element()
            }
            "service" => {
                let srch_custom_ext_inp = self.get_or_create_input(
                    "srch-custom-ext-input",
                    "添加自定义全文检索扩展名（如 .vue; .svelte; .prisma，支持分号/逗号批量）",
                    window,
                    cx,
                );

                let st = &self.search_service_status;
                let running = st.get("running").and_then(Value::as_bool).unwrap_or(false);
                let ws_bytes = st.get("workingSetBytes").and_then(Value::as_u64).unwrap_or(0);
                let priv_bytes = st.get("privateBytes").and_then(Value::as_u64).unwrap_or(0);
                let mft_drives = st.get("mftDriveCount").and_then(Value::as_u64).unwrap_or(0);
                let fallback_drives = st.get("fallbackDriveCount").and_then(Value::as_u64).unwrap_or(0);
                let scm_installed = st
                    .get("scmServiceInstalled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let index_backend = st
                    .get("indexBackend")
                    .and_then(Value::as_str)
                    .unwrap_or("standby");
                let raw_run_mode = st
                    .get("serviceRunMode")
                    .and_then(Value::as_str)
                    .unwrap_or("standby");
                let run_mode_zh = match raw_run_mode {
                    "scm_system" => "Windows 系统服务 (SCM)",
                    "portable_process" => "便携独立子进程",
                    _ if scm_installed => "Windows 系统服务 (待机)",
                    _ => "便携按需待机",
                };

                // 5 态架构诊断描述（彻底消灭 scm_system / portable_process 裸英文枚举）
                let (diag_title, diag_desc, diag_tone, highlight_install_mft) = if running {
                    match index_backend {
                        "directory_walk" => (
                            "目录扫描降级模式（建议安装系统 MFT 服务）".to_string(),
                            "当前以标准用户目录遍历扫描文件，速度和增量追踪弱于底层 NTFS MFT。点击「安装系统 MFT 服务」完成一次性 UAC 授权即可升级为毫秒级 USN 实时监听。".to_string(),
                            pal.warning,
                            true,
                        ),
                        "mixed" => (
                            format!("混合索引引擎（{mft_drives} 卷 MFT/USN · {fallback_drives} 卷目录扫描）"),
                            format!("NTFS 卷走高速 MFT + USN 实时追踪，其余非 NTFS/外接分区自动走目录扫描兜底 · 运行架构：{run_mode_zh}。"),
                            pal.accent,
                            false,
                        ),
                        _ => (
                            format!("NTFS MFT + USN 极速实时引擎在线（{mft_drives} 卷）"),
                            format!("零延迟监听文件系统变更，严格按需唤醒 · 运行架构：{run_mode_zh}。"),
                            pal.success,
                            !scm_installed,
                        ),
                    }
                } else if scm_installed {
                    (
                        "Windows 系统 MFT 服务已就绪 · 按需待机".to_string(),
                        "严格遵循 DEMAND_START 生命周期，未呼出秒搜前保持 0 MB 物理内存零驻留；首次呼出毫秒唤醒。".to_string(),
                        pal.success,
                        false,
                    )
                } else {
                    (
                        "便携按需待机（尚未安装系统 MFT 服务）".to_string(),
                        "当前处于免安装便携模式（0 MB 驻留）。推荐执行一次性 UAC 安装系统 MFT 服务，以后日常无需管理员权限即可享受全盘 NTFS MFT 秒搜。".to_string(),
                        pal.accent,
                        true,
                    )
                };

                let search_dom = self.domains.get("search");
                let enabled_drives_raw = search_dom
                    .and_then(|v| v.get("enabledDrives"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let all_drive_letters: Vec<String> = self
                    .search_drives
                    .iter()
                    .filter_map(|d| {
                        d.get("letter")
                            .and_then(Value::as_str)
                            .or_else(|| d.get("path").and_then(Value::as_str))
                            .and_then(|s| s.chars().next())
                            .map(|c| c.to_ascii_uppercase().to_string())
                    })
                    .collect();
                let enabled_drive_set: Vec<String> = if enabled_drives_raw.is_empty() {
                    all_drive_letters.clone()
                } else {
                    enabled_drives_raw
                        .split([',', ';'])
                        .map(|s| s.trim().trim_end_matches([':', '\\']).to_ascii_uppercase())
                        .filter(|s| !s.is_empty())
                        .collect()
                };

                let exclude_hidden = search_dom
                    .and_then(|v| {
                        v.get("excludeHidden")
                            .or_else(|| v.pointer("/uiPreferences/excludeHidden"))
                    })
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

                let excluded_dirs: Vec<String> = search_dom
                    .and_then(|v| {
                        v.get("customExcludedPaths")
                            .or_else(|| v.pointer("/uiPreferences/customExcludedPaths"))
                            .or_else(|| v.get("excludedPaths"))
                            .or_else(|| v.get("excludeDirs"))
                    })
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();

                let custom_formats: Vec<String> = search_dom
                    .and_then(|v| {
                        v.get("customContentFormats")
                            .or_else(|| v.pointer("/uiPreferences/customContentFormats"))
                    })
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                let disabled_formats: Vec<String> = search_dom
                    .and_then(|v| {
                        v.get("disabledContentFormats")
                            .or_else(|| v.pointer("/uiPreferences/disabledContentFormats"))
                    })
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();

                v_flex()
                    .gap(px(14.0))
                    // 1. 索引服务实时监控与 5 态架构诊断卡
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
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("全盘 NTFS MFT 索引服务监控"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child("严格按需启动 (DEMAND_START)，未呼出秒搜前零后台内存驻留"),
                                            ),
                                    )
                                    .child(if running {
                                        pulsing_status_pill("srch-svc-dot", pal.success, "索引服务在线", pal)
                                    } else {
                                        status_pill(pal.text_muted, "0 MB · 已停止待机", pal)
                                    }),
                            )
                            // 5 态架构诊断条
                            .child(notice_banner(
                                if highlight_install_mft { "circle-alert" } else { "shield" },
                                diag_tone,
                                diag_title,
                                diag_desc,
                                pal,
                            ))
                            // 操作按钮栏
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("srch-btn-start", "启动服务", BTN_H_STANDARD)
                                            .when(!highlight_install_mft, |b| b.primary())
                                            .when(highlight_install_mft, |b| b.outline())
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text = Some((
                                                        "当前为独立预览模式，请通过 Tools3000.exe 主程序启动索引服务".into(),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let q_toast = this.pending_toasts.clone();
                                                let q_act = this.pending_action_results.clone();
                                                let dirty = this.async_dirty.clone();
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
                                        std_button("srch-btn-install-mft", "安装系统 MFT 服务 (一次性 UAC)", BTN_H_STANDARD)
                                            .when(highlight_install_mft, |b| b.primary())
                                            .when(!highlight_install_mft, |b| b.outline())
                                            .icon(t3k_btn_icon("shield"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "search.installSystemService",
                                                    json!({}),
                                                    "已完成 Windows 系统 MFT 索引服务注册（保持按需启动零驻留）",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-refresh", "刷新状态", BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("refresh-cw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fetch_rpc_into("_search_status", "search.getServiceStatus", json!({}), cx);
                                                this.fetch_rpc_into("_search_drives", "search.getDrives", json!({}), cx);
                                                this.fetch_rpc_into("_search_cli", "search.getExternalCliInfo", json!({}), cx);
                                                this.toast_text = Some(("已刷新索引服务与磁盘实时状态".into(), false));
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        std_button("srch-btn-trim", "释放内存", BTN_H_STANDARD)
                                            .outline()
                                            .disabled(!running)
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
                                        std_button("srch-btn-stop", "停止服务", BTN_H_STANDARD)
                                            .outline()
                                            .disabled(!running)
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
                                            .icon(t3k_btn_icon("rotate-ccw"))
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
                                        std_button("srch-btn-open", "呼出秒搜", BTN_H_STANDARD)
                                            .ghost()
                                            .icon(t3k_btn_icon("search"))
                                            .on_click(|_, _, _| {
                                                push_host_command(HostUiCommand::ShowSearch {
                                                    initial_query: None,
                                                    folder_scope: None,
                                                    is_toggle: false,
                                                });
                                            }),
                                    ),
                            ),
                    )
                    // 2. 双维度内存与索引架构 4 枚扁平遥测卡
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .child(metric_tile(
                                "物理工作集 (Working Set)",
                                if running {
                                    format_bytes_human(ws_bytes)
                                } else {
                                    "0 MB · 已停止".into()
                                },
                                Some(if running {
                                    "常驻物理页占用".into()
                                } else {
                                    "按需待机零内存".into()
                                }),
                                running,
                                pal,
                            ))
                            .child(metric_tile(
                                "专用提交内存 (Private)",
                                if running {
                                    format_bytes_human(priv_bytes)
                                } else {
                                    "0 MB · 已停止".into()
                                },
                                Some("进程独占虚拟提交量".into()),
                                false,
                                pal,
                            ))
                            .child(metric_tile(
                                "实时索引卷分布",
                                if running {
                                    if fallback_drives > 0 {
                                        format!("{mft_drives} MFT / {fallback_drives} 扫描")
                                    } else {
                                        format!("{mft_drives} 个 MFT 卷")
                                    }
                                } else {
                                    format!("{} 个本机分区", self.search_drives.len())
                                },
                                Some(if scm_installed { "SCM 系统服务已安装".into() } else { "未注册系统服务".into() }),
                                false,
                                pal,
                            ))
                            .child(metric_tile(
                                "服务运行架构",
                                run_mode_zh,
                                None,
                                false,
                                pal,
                            )),
                    )
                    // 3. 可勾选的本机磁盘驱动器过滤卡片（含卷标 / FS / 总容量 / 剩余容量 / 全选反选）
                    .child({
                        let letters_all_btn = all_drive_letters.clone();
                        let letters_inv_btn = all_drive_letters.clone();
                        let enabled_inv_btn = enabled_drive_set.clone();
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
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(format!(
                                                        "索引驱动器范围 ({} / {} 已勾选)",
                                                        enabled_drive_set.len(),
                                                        self.search_drives.len()
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child("勾选需要参与秒搜检索的磁盘分区；取消勾选可立即屏蔽指定盘符"),
                                            ),
                                    )
                                    .when(!self.search_drives.is_empty(), |r| {
                                        r.child(
                                            h_flex()
                                                .flex_shrink_0()
                                                .gap(px(6.0))
                                                .child(
                                                    std_button("srch-drv-all", "全选", BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let joined = letters_all_btn.join(",");
                                                            let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "enabledDrives", json!(joined));
                                                            this.invoke_host_action_and_refresh(
                                                                "search.saveSettings",
                                                                json!({ "enabledDrives": joined }),
                                                                "已全选所有本机驱动器参与索引",
                                                                "search",
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    std_button("srch-drv-inv", "反选", BTN_H_COMPACT)
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let inverted: Vec<String> = letters_inv_btn
                                                                .iter()
                                                                .filter(|l| !enabled_inv_btn.iter().any(|e| e.eq_ignore_ascii_case(l)))
                                                                .cloned()
                                                                .collect();
                                                            if inverted.is_empty() {
                                                                this.toast_text = Some(("至少需保留 1 个驱动器参与索引".into(), true));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let joined = inverted.join(",");
                                                            let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "enabledDrives", json!(joined));
                                                            this.invoke_host_action_and_refresh(
                                                                "search.saveSettings",
                                                                json!({ "enabledDrives": joined }),
                                                                "已反选索引驱动器范围",
                                                                "search",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        )
                                    }),
                            )
                            .child(if self.search_drives.is_empty() {
                                div()
                                    .px(px(16.0))
                                    .py(px(12.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child("暂未探测到本机磁盘驱动器列表，点击上方「刷新状态」重试")
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .children(self.search_drives.iter().enumerate().map(|(di, d)| {
                                        let path = d.get("path").and_then(Value::as_str).unwrap_or("C:\\");
                                        let letter = d
                                            .get("letter")
                                            .and_then(Value::as_str)
                                            .and_then(|s| s.chars().next())
                                            .or_else(|| path.chars().next())
                                            .unwrap_or('C')
                                            .to_ascii_uppercase()
                                            .to_string();
                                        let fs = d.get("fileSystem").and_then(Value::as_str).unwrap_or("NTFS");
                                        let label = d.get("volumeLabel").and_then(Value::as_str).unwrap_or("");
                                        let total_b = d.get("totalBytes").and_then(Value::as_u64).unwrap_or(0);
                                        let free_b = d.get("freeBytes").and_then(Value::as_u64).unwrap_or(0);
                                        let used_ratio = if total_b > 0 {
                                            ((total_b.saturating_sub(free_b)) as f32 / total_b as f32).clamp(0.0, 1.0)
                                        } else {
                                            0.0
                                        };
                                        let checked = enabled_drive_set
                                            .iter()
                                            .any(|e| e.eq_ignore_ascii_case(&letter));
                                        let letter_clk = letter.clone();
                                        let set_clk = enabled_drive_set.clone();
                                        let all_clk = all_drive_letters.clone();

                                        h_flex()
                                            .id(SharedString::from(format!("srch-drv-row-{di}")))
                                            .min_h(px(46.0))
                                            .px(px(16.0))
                                            .py(px(8.0))
                                            .border_t_1()
                                            .border_color(pal.divider)
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(pal.wash))
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = set_clk.clone();
                                                if checked {
                                                    if next.len() <= 1 {
                                                        this.toast_text = Some(("至少需保留 1 个驱动器参与索引".into(), true));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    next.retain(|x| !x.eq_ignore_ascii_case(&letter_clk));
                                                } else if !next.iter().any(|x| x.eq_ignore_ascii_case(&letter_clk)) {
                                                    next.push(letter_clk.clone());
                                                }
                                                // 按盘符顺序整理
                                                next.sort_by_key(|l| {
                                                    all_clk
                                                        .iter()
                                                        .position(|a| a.eq_ignore_ascii_case(l))
                                                        .unwrap_or(99)
                                                });
                                                let joined = next.join(",");
                                                let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "enabledDrives", json!(joined));
                                                this.invoke_host_action_and_refresh(
                                                    "search.saveSettings",
                                                    json!({ "enabledDrives": joined }),
                                                    if checked {
                                                        format!("已取消索引驱动器 {letter_clk}:")
                                                    } else {
                                                        format!("已启用索引驱动器 {letter_clk}:")
                                                    },
                                                    "search",
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                h_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(10.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .size(px(18.0))
                                                            .flex_shrink_0()
                                                            .rounded(px(4.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .bg(if checked { pal.accent } else { pal.surface_bg })
                                                            .border_1()
                                                            .border_color(if checked { pal.accent } else { pal.border_strong })
                                                            .when(checked, |b| {
                                                                b.child(lucide_svg("check", 12.0).text_color(pal.on_accent))
                                                            }),
                                                    )
                                                    .child(
                                                        lucide_svg("hard-drive", 15.0)
                                                            .flex_shrink_0()
                                                            .text_color(if checked {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            }),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .gap(px(2.0))
                                                            .child(
                                                                h_flex()
                                                                    .w_full()
                                                                    .min_w_0()
                                                                    .gap(px(6.0))
                                                                    .items_center()
                                                                    .child(
                                                                        truncated_text_with_tooltip(
                                                                            SharedString::from(format!("srch-drv-lbl-{di}")),
                                                                            if label.is_empty() {
                                                                                path.to_string()
                                                                            } else {
                                                                                format!("{path} ({label})")
                                                                            },
                                                                            12.8,
                                                                            FontWeight::SEMIBOLD,
                                                                            if checked { pal.text_primary } else { pal.text_muted },
                                                                        )
                                                                        .max_w(px(320.0)),
                                                                    )
                                                                    .child(micro_tag(fs, fs.eq_ignore_ascii_case("NTFS"), pal)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w(px(150.0))
                                                                    .h(px(4.0))
                                                                    .rounded(px(99.0))
                                                                    .bg(pal.control_track)
                                                                    .overflow_hidden()
                                                                    .child(
                                                                        div()
                                                                            .h_full()
                                                                            .w(px((150.0 * used_ratio).max(4.0)))
                                                                            .bg(if used_ratio > 0.90 {
                                                                                pal.danger
                                                                            } else if checked {
                                                                                pal.accent
                                                                            } else {
                                                                                pal.text_muted
                                                                            }),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_shrink_0()
                                                    .items_end()
                                                    .gap(px(1.5))
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(format!("剩余 {}", format_bytes_human(free_b))),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(format!("总容量 {}", format_bytes_human(total_b))),
                                                    ),
                                            )
                                    }))
                                    .into_any_element()
                            })
                    })
                    // 4. 升级版排除目录与隐私屏蔽管理器（N/48 计数、批量粘贴、自动归一化、清空全部、excludeHidden 开关）
                    .child({
                        let dirs_len = excluded_dirs.len();
                        let has_dirs = dirs_len > 0;
                        let dirs_add = excluded_dirs.clone();
                        elevated_card(pal)
                            .p(px(16.0))
                            .gap(px(11.0))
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
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("排除索引目录与隐私屏蔽"),
                                            )
                                            .child(micro_tag(
                                                format!("{dirs_len} / {MAX_CUSTOM_EXCLUDED_PATHS}"),
                                                dirs_len >= MAX_CUSTOM_EXCLUDED_PATHS,
                                                pal,
                                            )),
                                    )
                                    .when(has_dirs, |r| {
                                        r.child(
                                            std_button("srch-excl-clear-all", "清空全部", BTN_H_COMPACT)
                                                .outline()
                                                .icon(t3k_btn_icon("trash-2"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_confirm_modal(
                                                        "清空自定义排除目录",
                                                        "确定要移除全部自定义排除索引目录吗？移除后这些路径将重新参与检索。",
                                                        "确认清空",
                                                        true,
                                                        "search.saveSettings",
                                                        json!({ "customExcludedPaths": [] }),
                                                        "已清空全部自定义排除目录",
                                                        "search",
                                                        cx,
                                                    );
                                                })),
                                        )
                                    }),
                            )
                            // excludeHidden 排除隐藏/系统文件开关
                            .child(
                                h_flex()
                                    .px(px(10.0))
                                    .py(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("排除隐藏文件与系统保护文件"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child("隐藏带 Hidden 属性的目录和文件，避免搜索结果被系统缓存文件干扰"),
                                            ),
                                    )
                                    .child(
                                        Switch::new("srch-excl-hidden-sw")
                                            .checked(exclude_hidden)
                                            .on_change(cx.listener(|this, checked, _, cx| {
                                                let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "excludeHidden", json!(*checked));
                                                this.invoke_host_action_and_refresh(
                                                    "search.saveSettings",
                                                    json!({ "excludeHidden": *checked }),
                                                    if *checked {
                                                        "已开启排除隐藏/系统文件"
                                                    } else {
                                                        "已关闭排除隐藏/系统文件"
                                                    },
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            // 浏览目录直接加入 + 分号/换行批量粘贴加入
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::SearchExcl)).cleanable(true)))
                                    .child(
                                        std_button("srch-excl-browse", "浏览并加入...", BTN_H_STANDARD)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("folder-open"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text = Some((
                                                        "请从主程序启动以浏览选择要排除索引的目录".into(),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let dirty = this.async_dirty.clone();
                                                call_rpc("settings", "search.browseExcludeDirectory", json!({}), move |v| {
                                                    push_control_async("srch_browse_excl", v, &dirty);
                                                });
                                                this.notify_async_dirty();
                                            })),
                                    )
                                    .child(
                                        std_button("srch-excl-add", "归一化加入", BTN_H_STANDARD)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("plus"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let raw = this.lazy_input(super::LazyInputSlot::SearchExcl).read(cx).value().to_string();
                                                let parsed = parse_multi_windows_paths(&raw);
                                                if parsed.is_empty() {
                                                    this.toast_text = Some((
                                                        "请输入或粘贴目录路径（支持用分号 ; 或换行批量添加多条路径）".into(),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let (next, added, dup, capped) = merge_excluded_paths(
                                                    &dirs_add,
                                                    &parsed,
                                                    MAX_CUSTOM_EXCLUDED_PATHS,
                                                );
                                                this.lazy_input(super::LazyInputSlot::SearchExcl).update(cx, |s, cx| s.set_value("", window, cx));
                                                if added > 0 {
                                                    let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "customExcludedPaths", json!(next));
                                                    let msg = if capped {
                                                        format!("已添加 {added} 个目录（已达 {MAX_CUSTOM_EXCLUDED_PATHS} 条上限，多余条目已忽略）")
                                                    } else {
                                                        format!("已归一化添加 {added} 个排除索引目录")
                                                    };
                                                    this.invoke_host_action_and_refresh(
                                                        "search.saveSettings",
                                                        json!({ "customExcludedPaths": next }),
                                                        msg,
                                                        "search",
                                                        cx,
                                                    );
                                                } else if capped {
                                                    this.toast_text = Some((
                                                        format!("排除目录数量已达上限（{MAX_CUSTOM_EXCLUDED_PATHS} 条）"),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                } else if dup > 0 {
                                                    this.toast_text = Some(("所输入的路径均已在排除列表中".into(), false));
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child("提示：支持粘贴带引号路径及分号 `;` / 换行批量多路径，自动统一为标准反斜杠格式并大小写去重。"),
                            )
                            .child(if !has_dirs {
                                h_flex()
                                    .p(px(12.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(lucide_svg("shield", 18.0).text_color(pal.accent_text))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("隐私护盾已就绪 · 暂未添加自定义排除目录"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child("在此添加的私密文件夹将被全链路屏蔽：文件名秒搜、文档全文检索、CLI 与 MCP AI 查询均无法触及。"),
                                            ),
                                    )
                                    .into_any_element()
                            } else {
                                let all_dirs = excluded_dirs.clone();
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
                                                    .child(
                                                        lucide_svg("folder", 14.0)
                                                            .flex_shrink_0()
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!("srch-excl-path-{i}")),
                                                            dir,
                                                            12.2,
                                                            FontWeight::MEDIUM,
                                                            pal.text_primary,
                                                        )
                                                        .flex_1(),
                                                    ),
                                            )
                                            .child(
                                                flat_trash_button(
                                                    SharedString::from(format!("srch-excl-del-{i}")),
                                                    "移除排除目录",
                                                    pal,
                                                )
                                                .flex_shrink_0()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = list_now.clone();
                                                    next.retain(|x| !x.eq_ignore_ascii_case(&dir_rm));
                                                    let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "customExcludedPaths", json!(next));
                                                    this.invoke_host_action_and_refresh(
                                                        "search.saveSettings",
                                                        json!({ "customExcludedPaths": next }),
                                                        "已移除搜索排除目录",
                                                        "search",
                                                        cx,
                                                    );
                                                })),
                                            )
                                    }))
                                    .into_any_element()
                            })
                    })
                    // 5. 全文检索扩展名管理器（4 大类别预设芯片 + 自定义扩展名增删）
                    .child({
                        let cust_add = custom_formats.clone();
                        let dis_add = disabled_formats.clone();
                        let ext_inp_save = srch_custom_ext_inp.clone();
                        let cust_list_copy = custom_formats.clone();
                        let dis_list_copy = disabled_formats.clone();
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
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("全文检索 (content:) 支持格式管理"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child("点击大类开关或单个扩展名芯片即可精细控制正文穿透扫描范围，支持增删自定义扩展名"),
                                            ),
                                    )
                                    .child(
                                        std_button("srch-fmt-reset", "恢复默认格式", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "disabledContentFormats", json!([]));
                                                this.invoke_host_action_and_refresh(
                                                    "search.saveSettings",
                                                    json!({ "disabledContentFormats": [] }),
                                                    "已恢复全部内置全文检索扩展名为默认启用",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            // 4 大常用类别预设芯片卡片
                            .children(SEARCH_CONTENT_FORMAT_CATEGORIES.iter().enumerate().map(
                                |(ci, (cid, cname, cicon, exts))| {
                                    let enabled_cnt = exts
                                        .iter()
                                        .filter(|e| !disabled_formats.iter().any(|d| d.eq_ignore_ascii_case(e)))
                                        .count();
                                    let cat_any_enabled = enabled_cnt > 0;
                                    let dis_cat = disabled_formats.clone();
                                    let expand_key = format!("srch_fmt_exp_{cid}");
                                    let is_exp = *self.ui_flags.get(&expand_key).unwrap_or(&(ci == 0));

                                    v_flex()
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .p(px(10.0))
                                        .gap(px(8.0))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    h_flex()
                                                        .id(SharedString::from(format!("srch-fmt-cat-hd-{cid}")))
                                                        .flex_1()
                                                        .cursor_pointer()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.ui_flags.insert(expand_key.clone(), !is_exp);
                                                            cx.notify();
                                                        }))
                                                        .child(lucide_svg(cicon, 14.0).text_color(pal.accent_text))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .child(*cname),
                                                        )
                                                        .child(micro_tag(
                                                            format!("{enabled_cnt} / {}", exts.len()),
                                                            cat_any_enabled,
                                                            pal,
                                                        ))
                                                        .child(
                                                            lucide_svg(
                                                                if is_exp { "chevron-down" } else { "chevron-right" },
                                                                13.5,
                                                            )
                                                            .text_color(pal.text_muted),
                                                        ),
                                                )
                                                .child(
                                                    Switch::new(SharedString::from(format!("srch-fmt-cat-sw-{cid}")))
                                                        .checked(cat_any_enabled)
                                                        .on_change(cx.listener(move |this, next_en, _, cx| {
                                                            let mut next_dis = dis_cat.clone();
                                                            if *next_en {
                                                                next_dis.retain(|d| {
                                                                    !exts.iter().any(|e| e.eq_ignore_ascii_case(d))
                                                                });
                                                            } else {
                                                                for e in *exts {
                                                                    if !next_dis.iter().any(|d| d.eq_ignore_ascii_case(e)) {
                                                                        next_dis.push((*e).to_string());
                                                                    }
                                                                }
                                                            }
                                                            let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "disabledContentFormats", json!(next_dis));
                                                            this.invoke_host_action_and_refresh(
                                                                "search.saveSettings",
                                                                json!({ "disabledContentFormats": next_dis }),
                                                                if *next_en {
                                                                    format!("已启用「{cname}」全文检索")
                                                                } else {
                                                                    format!("已停用「{cname}」全文检索")
                                                                },
                                                                "search",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        )
                                        .when(is_exp, |card| {
                                            card.child(
                                                h_flex()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .children(exts.iter().map(|ext| {
                                                        let ext_s = *ext;
                                                        let is_en = !disabled_formats
                                                            .iter()
                                                            .any(|d| d.eq_ignore_ascii_case(ext_s));
                                                        let dis_now = disabled_formats.clone();
                                                        selectable_chip(
                                                            SharedString::from(format!("srch-ext-{cid}-{ext_s}")),
                                                            format!(".{ext_s}"),
                                                            is_en,
                                                            pal,
                                                        )
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let mut next_dis = dis_now.clone();
                                                            if is_en {
                                                                if !next_dis.iter().any(|d| d.eq_ignore_ascii_case(ext_s)) {
                                                                    next_dis.push(ext_s.to_string());
                                                                }
                                                            } else {
                                                                next_dis.retain(|d| !d.eq_ignore_ascii_case(ext_s));
                                                            }
                                                            let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "disabledContentFormats", json!(next_dis));
                                                            this.invoke_host_action_and_refresh(
                                                                "search.saveSettings",
                                                                json!({ "disabledContentFormats": next_dis }),
                                                                format!(
                                                                    "{} .{ext_s} 全文检索",
                                                                    if is_en { "已排除" } else { "已启用" }
                                                                ),
                                                                "search",
                                                                cx,
                                                            );
                                                        }))
                                                    })),
                                            )
                                        })
                                },
                            ))
                            // 自定义扩展名增删区
                            .child(flat_divider(pal))
                            .child(
                                v_flex()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(format!("自定义文本扩展名 ({})", custom_formats.len())),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .child(div().flex_1().min_w_0().child(Input::new(&srch_custom_ext_inp).cleanable(true)))
                                            .child(
                                                std_button("srch-custom-ext-add", "添加扩展名", BTN_H_STANDARD)
                                                    .flex_shrink_0()
                                                    .outline()
                                                    .icon(t3k_btn_icon("plus"))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        let raw = ext_inp_save.read(cx).value().to_string();
                                                        let mut next_cust = cust_add.clone();
                                                        let mut next_dis = dis_add.clone();
                                                        let mut added_cnt = 0usize;
                                                        for tok in raw.split([',', ';', ' ', '\t', '\r', '\n']) {
                                                            let clean = tok
                                                                .trim()
                                                                .trim_start_matches('*')
                                                                .trim_start_matches('.')
                                                                .to_ascii_lowercase();
                                                            if clean.is_empty()
                                                                || clean.len() > 16
                                                                || !clean.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                                                            {
                                                                continue;
                                                            }
                                                            if !next_cust.iter().any(|x| x == &clean) {
                                                                next_cust.push(clean.clone());
                                                                added_cnt += 1;
                                                            }
                                                            next_dis.retain(|x| x != &clean);
                                                        }
                                                        if added_cnt == 0 {
                                                            this.toast_text = Some((
                                                                "请输入有效的扩展名（如 log、prisma、mdx），可逗号/分号分隔".into(),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        ext_inp_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                        let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "customContentFormats", json!(next_cust));
                                                        write_dotted_value(dom, "disabledContentFormats", json!(next_dis));
                                                        this.invoke_host_action_and_refresh(
                                                            "search.saveSettings",
                                                            json!({
                                                                "customContentFormats": next_cust,
                                                                "disabledContentFormats": next_dis,
                                                            }),
                                                            format!("已添加 {added_cnt} 个自定义全文检索扩展名"),
                                                            "search",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .when(!custom_formats.is_empty(), |col| {
                                        col.child(
                                            h_flex()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(custom_formats.into_iter().enumerate().map(|(i, ext)| {
                                                    let ext_rm = ext.clone();
                                                    let list_now = cust_list_copy.clone();
                                                    let dis_now = dis_list_copy.clone();
                                                    h_flex()
                                                        .h(px(26.0))
                                                        .pl(px(9.0))
                                                        .pr(px(4.0))
                                                        .rounded(px(R_CONTROL))
                                                        .bg(pal.accent_soft)
                                                        .border_1()
                                                        .border_color(pal.accent_border)
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.accent_text)
                                                                .child(format!(".{ext}")),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("srch-cext-del-{i}")))
                                                                .size(px(18.0))
                                                                .rounded(px(4.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .hover(move |s| s.bg(pal.wash_strong))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    let mut next_cust = list_now.clone();
                                                                    next_cust.retain(|x| !x.eq_ignore_ascii_case(&ext_rm));
                                                                    let mut next_dis = dis_now.clone();
                                                                    next_dis.retain(|x| !x.eq_ignore_ascii_case(&ext_rm));
                                                                    let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                                    write_dotted_value(dom, "customContentFormats", json!(next_cust));
                                                                    this.invoke_host_action_and_refresh(
                                                                        "search.saveSettings",
                                                                        json!({
                                                                            "customContentFormats": next_cust,
                                                                            "disabledContentFormats": next_dis,
                                                                        }),
                                                                        format!("已删除自定义扩展名 .{ext_rm}"),
                                                                        "search",
                                                                        cx,
                                                                    );
                                                                }))
                                                                .child(lucide_svg("x", 11.5).text_color(pal.accent_text)),
                                                        )
                                                })),
                                        )
                                    }),
                            )
                    })
                    .into_any_element()
            }
            "integration" => {
                // 同步允许根目录白名单与额外排除路径输入框
                let allowed_roots_inp = self.get_or_create_input(
                    "srch-ext-allowed-roots",
                    "允许访问的根目录白名单（留空表示不限；多路径用分号 ; 分隔，如 D:\\Projects;E:\\Docs）",
                    window,
                    cx,
                );
                let excl_paths_inp = self.get_or_create_input(
                    "srch-ext-exclude-paths",
                    "额外禁止 CLI/MCP 访问的路径（多路径用分号 ; 分隔，如 C:\\Secrets;D:\\Finance）",
                    window,
                    cx,
                );
                let backend_allowed = self
                    .domains
                    .get("search")
                    .and_then(|v| v.get("externalApiAllowedRoots"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let backend_excl = self
                    .domains
                    .get("search")
                    .and_then(|v| v.get("externalApiExcludePaths"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                sync_input_from_backend(
                    &mut self.text_input_last_backend,
                    "srch-ext-allowed-roots",
                    &backend_allowed,
                    &allowed_roots_inp,
                    window,
                    cx,
                );
                sync_input_from_backend(
                    &mut self.text_input_last_backend,
                    "srch-ext-exclude-paths",
                    &backend_excl,
                    &excl_paths_inp,
                    window,
                    cx,
                );

                let ipc_obj = self.search_service_status.get("everythingIpc");
                let ipc_enabled = ipc_obj
                    .and_then(|v| v.get("enabled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let ipc_active = ipc_obj
                    .and_then(|v| v.get("active"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let ipc_conflict = ipc_obj
                    .and_then(|v| v.get("conflictWithNativeEverything"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let ipc_queries = ipc_obj
                    .and_then(|v| v.get("handledQueries"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);

                let cli_installed = self
                    .search_cli_info
                    .get("installed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let cli_version = self
                    .search_cli_info
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let exe_path = self
                    .search_cli_info
                    .get("executablePath")
                    .or_else(|| self.search_cli_info.get("cliPath"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("tools3000-cli.exe")
                    .to_string();

                // P0 致命 Bug 修复：MCP JSON 严格输出 {"mcpServers":{"tools3000-search":{"command":"<exe>","args":["mcp"]}}}
                let standard_mcp_json = serde_json::to_string_pretty(&json!({
                    "mcpServers": {
                        "tools3000-search": {
                            "command": exe_path,
                            "args": ["mcp"]
                        }
                    }
                }))
                .unwrap_or_default();
                let claude_code_cmd = format!(
                    "claude mcp add tools3000-search -- \"{exe_path}\" mcp"
                );
                let terminal_cmds: [(&'static str, String); 3] = [
                    (
                        "文件名与扩展名极速检索（JSON 输出）",
                        format!("\"{exe_path}\" search \"report\" --ext pdf,docx --limit 20 --json"),
                    ),
                    (
                        "穿透目录全文内容检索（含上下文片段）",
                        format!("\"{exe_path}\" content \"TODO\" --scope \"C:\\Projects\" --max-snippet-chars 200 --json"),
                    ),
                    (
                        "只读查询索引服务健康状态（绝不拉起服务）",
                        format!("\"{exe_path}\" status --no-start --json"),
                    ),
                ];

                let active_preset = self
                    .ui_strings
                    .get("srch_integ_preset")
                    .cloned()
                    .unwrap_or_else(|| "mcp_json".to_string());
                let preset_tabs: &[(&'static str, &'static str)] = &[
                    ("mcp_json", "Cursor / Claude Desktop / Antigravity JSON"),
                    ("claude_code", "Claude Code CLI"),
                    ("terminal_cli", "Terminal CLI (3 条命令)"),
                ];

                let allowed_save = allowed_roots_inp.clone();
                let excl_save = excl_paths_inp.clone();
                let mcp_copy = standard_mcp_json.clone();
                let cc_copy = claude_code_cmd.clone();

                v_flex()
                    .gap(px(14.0))
                    // 1. CLI / MCP 接入工作台 + 3 预设 Tab + 零信任安全护栏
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
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("AI 编程助手 MCP 接入与 CLI 命令行工具"),
                                            )
                                            .child(
                                                truncated_text_with_tooltip(
                                                    "srch-cli-exe-path",
                                                    format!("已探测可执行文件：{exe_path}"),
                                                    11.8,
                                                    FontWeight::MEDIUM,
                                                    pal.text_muted,
                                                )
                                                .w_full(),
                                            ),
                                    )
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
                                    )),
                            )
                            // 零信任安全护栏横幅
                            .child(notice_banner(
                                "shield",
                                pal.success,
                                "零信任本地只读安全护栏已永久锁定",
                                "外部 CLI / MCP 通道仅开放只读检索能力、严格遵守 DEMAND_START 按需启动绝不偷跑，且在底层永久硬拦截 .ssh / .aws / .env / 私钥与各类敏感凭据目录。",
                                pal,
                            ))
                            // 3 预设切换分段器
                            .child(
                                segmented_track(pal)
                                    .w_full()
                                    .flex_wrap()
                                    .children(preset_tabs.iter().map(|(pid, plbl)| {
                                        let next_p = (*pid).to_string();
                                        segmented_item(
                                            SharedString::from(format!("srch-ipre-{pid}")),
                                            *plbl,
                                            active_preset == *pid,
                                            26.0,
                                            pal,
                                        )
                                        .flex_1()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui_strings.insert("srch_integ_preset".into(), next_p.clone());
                                            cx.notify();
                                        }))
                                    })),
                            )
                            // 预设内容区（取消截断，全部采用多行完整可读等宽代码块）
                            .child(match active_preset.as_str() {
                                "claude_code" => v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child("在终端中运行以下命令，即可将 Tools3000 全盘搜索注册为 Claude Code 的原生 MCP Server："),
                                            )
                                            .child(
                                                std_button("srch-cp-cc", "一键复制", BTN_H_COMPACT)
                                                    .flex_shrink_0()
                                                    .primary()
                                                    .icon(t3k_btn_icon("copy"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.invoke_host_action(
                                                            "system.copyText",
                                                            json!({ "text": cc_copy }),
                                                            "已复制 Claude Code MCP 注册命令".into(),
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .px(px(12.0))
                                            .py(px(10.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.control_track)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .font_family(cached_mono_font_family())
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .whitespace_normal()
                                            .child(claude_code_cmd),
                                    )
                                    .into_any_element(),
                                "terminal_cli" => v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .children(terminal_cmds.into_iter().enumerate().map(|(ci, (desc, cmd))| {
                                        let cp = cmd.clone();
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .p(px(11.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.control_track)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(6.0))
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_secondary)
                                                            .child(desc),
                                                    )
                                                    .child(
                                                        std_button(
                                                            SharedString::from(format!("srch-cp-tcli-{ci}")),
                                                            "复制命令",
                                                            BTN_H_COMPACT,
                                                        )
                                                        .flex_shrink_0()
                                                        .outline()
                                                        .icon(t3k_btn_icon("copy"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.invoke_host_action(
                                                                "system.copyText",
                                                                json!({ "text": cp }),
                                                                format!("已复制命令：{desc}"),
                                                                cx,
                                                            );
                                                        })),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .whitespace_normal()
                                                    .child(cmd),
                                            )
                                    }))
                                    .into_any_element(),
                                _ => v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child("粘贴到 Cursor / Claude Desktop / Antigravity 的 MCP 配置文件中（标准 args: [\"mcp\"]）："),
                                            )
                                            .child(
                                                std_button("srch-cp-mcp-json", "复制完整 JSON", BTN_H_COMPACT)
                                                    .flex_shrink_0()
                                                    .primary()
                                                    .icon(t3k_btn_icon("copy"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.invoke_host_action(
                                                            "system.copyText",
                                                            json!({ "text": mcp_copy }),
                                                            "已复制标准 MCP Server JSON 配置".into(),
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .p(px(12.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.control_track)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(2.5))
                                            .children(standard_mcp_json.lines().map(|line| {
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .whitespace_normal()
                                                    .child(line.to_string())
                                            })),
                                    )
                                    .into_any_element(),
                            }),
                    )
                    // 2. 外部 API 访问白名单与排除策略卡片
                    .child(
                        elevated_card(pal)
                            .p(px(16.0))
                            .gap(px(11.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("CLI / MCP 访问白名单与额外排除策略"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child("细粒度收紧 AI 助手与命令行工具可检索的目录边界"),
                                            ),
                                    )
                                    .child(
                                        std_button("srch-ext-policy-save", "保存访问规则", BTN_H_STANDARD)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let roots = allowed_save.read(cx).value().trim().to_string();
                                                let excls = excl_save.read(cx).value().trim().to_string();
                                                this.text_input_last_backend
                                                    .insert("srch-ext-allowed-roots".into(), roots.clone());
                                                this.text_input_last_backend
                                                    .insert("srch-ext-exclude-paths".into(), excls.clone());
                                                let dom = this.domains.entry("search".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "externalApiAllowedRoots", json!(roots));
                                                write_dotted_value(dom, "externalApiExcludePaths", json!(excls));
                                                this.invoke_host_action_and_refresh(
                                                    "search.saveSettings",
                                                    json!({
                                                        "externalApiAllowedRoots": roots,
                                                        "externalApiExcludePaths": excls,
                                                    }),
                                                    "已保存外部 CLI / MCP 访问白名单与排除规则",
                                                    "search",
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("允许访问根目录白名单"),
                                    )
                                    .child(Input::new(&allowed_roots_inp).cleanable(true)),
                            )
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child("额外禁止访问路径"),
                                    )
                                    .child(Input::new(&excl_paths_inp).cleanable(true)),
                            ),
                    )
                    // 3. Everything 1.4 IPC 3 态实时状态卡（冲突避让 / 活跃 + 查询计数 / 待机）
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
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("Everything 1.4 IPC 兼容桥状态"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child("让 Total Commander、Listary 等支持 Everything IPC 的工具透明接入 Tools3000 索引"),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(if ipc_conflict {
                                                status_pill(pal.warning, "冲突自动避让", pal)
                                            } else if ipc_active {
                                                pulsing_status_pill("srch-ev-ipc-dot", pal.success, "IPC 桥接活跃", pal)
                                            } else if ipc_enabled {
                                                status_pill(pal.accent, "已开启 · 等待唤醒", pal)
                                            } else {
                                                status_pill(pal.text_muted, "IPC 桥未开启", pal)
                                            })
                                            .child(micro_tag(
                                                format!("已处理查询 {ipc_queries} 次"),
                                                ipc_queries > 0,
                                                pal,
                                            )),
                                    ),
                            )
                            .when(ipc_conflict, |c| {
                                c.child(notice_banner(
                                    "circle-alert",
                                    pal.warning,
                                    "检测到本机正在运行原生 Everything 进程，已自动静默避让",
                                    "为防止 WM_COPYDATA 窗口类冲突，Tools3000 已主动让出 Everything IPC 槽位；关闭原生 Everything 后将自动接管。",
                                    pal,
                                ))
                            }),
                    )
                    .into_any_element()
            }
            "syntax" => {
                // 表 1：运算符与组合（7 条）
                let ops_rows: &[(&str, &str, &str)] = &[
                    ("空格 (AND)", "report 2026", "同时匹配多个词项（默认逻辑与）"),
                    ("| / OR", "ext:jpg | ext:png", "逻辑或，满足任意一个条件即命中"),
                    ("! / NOT", "report !draft", "逻辑非，排除包含指定词项的文件"),
                    ("\" \"", "\"Program Files\"", "英文双引号精确匹配含空格的完整短语"),
                    ("*", "*.tsx / *2026*.pdf", "通配任意长度的零个或多个字符"),
                    ("?", "log_202?.txt", "通配单个任意字符"),
                    ("\\ / /", "gzml\\user", "跨目录路径通配，原生支持中文拼音与正反斜杠"),
                ];
                // 表 2：过滤器与修饰符（覆盖全部 17 项核心过滤器与修饰符）
                let filter_rows: &[(&str, &str, &str)] = &[
                    ("ext:", "ext:pdf;docx;xlsx", "按一个或多个扩展名精确过滤（分号分隔）"),
                    ("file:", "file: README", "仅匹配文件，排除所有文件夹"),
                    ("folder: / dir:", "folder: build", "仅匹配文件夹目录，排除普通文件"),
                    ("path:", "path:windows\\system32", "在完整父路径 + 文件名中匹配关键词"),
                    ("parent: / p:", "parent:src\\views", "限定直接父目录路径匹配（支持拼音缩写）"),
                    ("c:\\ / d:\\", "d:\\projects\\ *.rs", "限定在指定磁盘盘符或目录下检索"),
                    ("exact:", "exact:Cargo.toml", "严格完整文件名匹配，禁止子串模糊命中"),
                    ("content:", "content:SELECT", "穿透检索文档、代码、PDF、Office 与图纸正文"),
                    ("case: / cs:", "case:Tools3000", "严格区分英文字母大小写匹配"),
                    ("pinyin: / py:", "pinyin:jh", "显式开启中文全拼与拼音首字母检索"),
                    ("nopy:", "nopy:wd", "禁用本词项拼音匹配，仅按原始英文字母匹配"),
                    ("b: / bm:", "b:github", "离线检索 Edge / Chrome / Brave 浏览器书签"),
                    ("app:", "app:code", "离线速搜已安装应用与便携软件（不唤醒 MFT 服务）"),
                    ("cmd:", "cmd:services", "直达 35+ Windows 系统内置命令（如 env/hosts/taskmgr）"),
                    ("set:", "set:display", "直达 85+ Windows 系统设置项（如 wifi/proxy/bluetooth）"),
                    ("size:", "size:>10mb / size:1mb..50mb", "按文件大小筛选（支持 kb/mb/gb 与 > < .. 区间）"),
                    ("dm:", "dm:today / dm:thisweek", "按修改日期筛选（today/yesterday/thisweek/YYYY-MM）"),
                ];
                // 表 3：正则表达式速查手册（10 条，搭配 regex: 使用）
                let regex_rows: &[(&str, &str, &str)] = &[
                    ("a|b", "regex:foo|bar", "匹配 a 或 b 任意分支"),
                    (".", "regex:v1.0", "匹配除换行符外的任意单个字符"),
                    ("[abc]", "regex:img_[123]", "匹配方括号集合内任意单个字符"),
                    ("[^abc]", "regex:^[^_]\\w+", "否定字符集，匹配不在集合内的任意字符"),
                    ("[a-z] / [0-9]", "regex:[0-9]{4}", "字符范围匹配小写字母或数字"),
                    ("^", "regex:^IMG_", "锚定文件名起始位置"),
                    ("$", "regex:\\.bak$", "锚定文件名结束位置"),
                    ("* / + / ?", "regex:app_\\d+\\.log", "量词重复：0+ 次 (*) / 1+ 次 (+) / 0 或 1 次 (?)"),
                    ("{n} / {n,m}", "regex:\\d{4,8}", "精确重复 n 次，或重复 n 至 m 次"),
                    ("\\", "regex:v1\\.2\\.0", "转义正则特殊元字符（如 \\. 匹配真实小数点）"),
                ];

                let render_syntax_table = |id_pfx: &'static str,
                                           title: &'static str,
                                           subtitle: &'static str,
                                           rows: &[(&'static str, &'static str, &'static str)],
                                           cx: &mut Context<Self>| {
                    elevated_card(pal)
                        .overflow_hidden()
                        .child(
                            h_flex()
                                .px(px(16.0))
                                .py(px(11.0))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .gap(px(1.5))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(subtitle),
                                        ),
                                )
                                .child(micro_tag(format!("{} 条", rows.len()), false, pal)),
                        )
                        .children(rows.iter().enumerate().map(|(i, (syn, example, desc))| {
                            let ex_cp = (*example).to_string();
                            h_flex()
                                .w_full()
                                .px(px(16.0))
                                .py(px(9.0))
                                .border_t_1()
                                .border_color(pal.divider)
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(kbd_cap(*syn, pal))
                                        .child(micro_tag(*example, true, pal)),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(*desc),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("srch-syn-cp-{id_pfx}-{i}")),
                                                "copy",
                                                "复制示例语法",
                                                24.0,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "system.copyText",
                                                    json!({ "text": ex_cp }),
                                                    format!("已复制搜索示例：{ex_cp}"),
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                        }))
                };

                v_flex()
                    .gap(px(14.0))
                    .child(render_syntax_table(
                        "ops",
                        "表 1 · 逻辑运算符与路径通配符",
                        "自由组合与、或、非、精确短语与跨目录拼音通配",
                        ops_rows,
                        cx,
                    ))
                    .child(render_syntax_table(
                        "flt",
                        "表 2 · 专业过滤器、作用域与内置指令前缀",
                        "支持扩展名、类型、路径、全文穿透、大小写、拼音、书签、应用/系统指令、体积与修改日期",
                        filter_rows,
                        cx,
                    ))
                    .child(render_syntax_table(
                        "rgx",
                        "表 3 · 正则表达式速查手册 (搭配 regex: 前缀)",
                        "在搜索框中输入 regex:<模式> 即可使用完整正则语法精准定位文件",
                        regex_rows,
                        cx,
                    ))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2.0 鼠标手势新建 / 编辑居中悬浮模态窗（独立于列表滚轴，随点随现、底栏常驻）
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_gesture_editor_modal(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.gesture_editor_open {
            return None;
        }

        let gst_code_inp = self.get_or_create_input(
            "gst-edit-code",
            "手势编码（如 D-R / Middle+L / LeftEdge+WheelUp）",
            window,
            cx,
        );
        if let Some(captured) = self.ui_values.remove("gst_screen_record_captured") {
            if let Some(code_str) = captured
                .get("code")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let owned = code_str.to_string();
                gst_code_inp.update(cx, |s, cx| s.set_value(owned, window, cx));
            }
        }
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
            "请选择下方内置功能",
            window,
            cx,
        );
        let gst_bparam_inp = self.get_or_create_input(
            "gst-edit-builtin-param",
            "可选参数（分屏布局名称或工作区 ID）",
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
        let gst_match_cmd_inp = self.get_or_create_input(
            "gst-edit-match-cmdline",
            "可选命令行 / Profile 匹配关键字（激活/切换模式按命令行精确区分多实例）",
            window,
            cx,
        );
        let gst_match_title_inp = self.get_or_create_input(
            "gst-edit-match-title",
            "可选窗口标题匹配关键字（激活/切换模式优先匹配含该标题的窗口）",
            window,
            cx,
        );
        let gst_sdir_inp = self.get_or_create_input(
            "gst-edit-shell-workdir",
            "自定义工作目录（如 D:\\Projects，支持 {{dir}}）",
            window,
            cx,
        );
        let gst_scmd_area = self.get_or_create_textarea(
            "gst-edit-shell-cmd-area",
            "多行 Shell 命令（支持 {{dir}} / {{file}} / {{title}} / {{exe}} / {{clipboard}}；keep_open 模式下可留空直接打开终端）",
            3,
            8,
            window,
            cx,
        );
        let gst_lua_area = self.get_or_create_textarea(
            "gst-edit-lua-area",
            "-- Lua 本地自动化脚本示例\nt3k.toast('Hello from Tools3000!')",
            4,
            12,
            window,
            cx,
        );

        let is_screen_recording = self
            .ui_flags
            .get("gst_screen_recording")
            .copied()
            .unwrap_or(false);
        let manual_tweak_open = self
            .ui_flags
            .get("gst_manual_tweak_open")
            .copied()
            .unwrap_or(false);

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

        let cur_bcmd_id = gst_bcmd_inp
            .read(cx)
            .value()
            .trim()
            .parse::<i64>()
            .unwrap_or(-1);
        let gst_builtin_picker_el = if self.gesture_edit_action_type == 2 {
            Some(self.render_builtin_command_picker(
                "gst",
                cur_bcmd_id,
                Some(&gst_bparam_inp),
                Some(&gst_bcmd_inp),
                Some(&gst_name_inp),
                Some(&gst_desc_inp),
                None,
                pal,
                window,
                cx,
            ))
        } else {
            None
        };

        let run_mode_now = self
            .ui_strings
            .get("gst_edit_run_mode")
            .cloned()
            .unwrap_or_else(|| "always_new".to_string());
        let shell_type_now = self
            .ui_strings
            .get("gst_edit_shell_type")
            .cloned()
            .unwrap_or_else(|| "powershell".to_string());
        let shell_style_now = self
            .ui_strings
            .get("gst_edit_shell_style")
            .cloned()
            .unwrap_or_else(|| "keep_open".to_string());
        let shell_wdmode_now = self
            .ui_strings
            .get("gst_edit_shell_wdmode")
            .cloned()
            .unwrap_or_else(|| "context_window".to_string());
        let shell_use_wt_now = *self.ui_flags.get("gst_edit_shell_wt").unwrap_or(&false);
        let shell_admin_now = *self.ui_flags.get("gst_edit_shell_admin").unwrap_or(&false);
        let hk_recording_gst = self.inline_hotkey_target.as_deref() == Some("gst-hotkey");

        let cur_code_preview = gst_code_inp.read(cx).value().to_string();
        let (prev_pfx, prev_track) = format_gesture_code_pretty(&cur_code_preview);
        let (cur_edge, cur_btn, cur_mods, cur_bare) = parse_gesture_code_parts(&cur_code_preview);
        let (exact_conflict, prefix_conflicts) = detect_gesture_conflicts(
            &cur_code_preview,
            &mappings,
            self.gesture_editing_idx,
            self.gesture_edit_instant,
        );
        let adv_opts_open = *self.ui_flags.get("gst_ed_adv_open").unwrap_or(&false);
        let active_adv_count = usize::from(self.gesture_edit_instant) + usize::from(self.gesture_edit_silent);
        let track_segs: Vec<String> = if matches!(cur_bare.as_str(), "" | "WHEELUP" | "WHEELDOWN" | "CLICK") {
            Vec::new()
        } else {
            cur_bare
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
        };

        let vp = window.viewport_size();
        let modal_w = (f32::from(vp.width) - 56.0).clamp(540.0, 760.0);
        let modal_max_h = (f32::from(vp.height) - 68.0).clamp(460.0, 720.0);
        let is_narrow = modal_w < 620.0;

        let prof_name_for_save = active_profile_name.clone();
        let mappings_for_save = mappings.clone();
        let triggers_for_save = active_trigger_states.clone();
        let code_in_1 = gst_code_inp.clone();
        let code_in_2 = gst_code_inp.clone();
        let code_in_3 = gst_code_inp.clone();
        let code_in_pop = gst_code_inp.clone();
        let code_in_preset = gst_code_inp.clone();
        let code_in_save = gst_code_inp.clone();
        let name_in_save = gst_name_inp.clone();
        let desc_in_save = gst_desc_inp.clone();
        let ks_in_quick = gst_ks_inp.clone();
        let ks_in_save = gst_ks_inp.clone();
        let bcmd_in_save = gst_bcmd_inp.clone();
        let bparam_in_save = gst_bparam_inp.clone();
        let ppath_in_save = gst_ppath_inp.clone();
        let pargs_in_save = gst_pargs_inp.clone();
        let mcmd_in_save = gst_match_cmd_inp.clone();
        let mtitle_in_save = gst_match_title_inp.clone();
        let sdir_in_save = gst_sdir_inp.clone();
        let scmd_in_var = gst_scmd_area.clone();
        let scmd_in_tpl = gst_scmd_area.clone();
        let scmd_in_save = gst_scmd_area.clone();
        let name_in_tpl = gst_name_inp.clone();
        let lua_in_save = gst_lua_area.clone();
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
        let trigger_presets: &[(&'static str, &'static str)] = &[
            ("TopEdge+WheelUp", "上边缘滚轮上"),
            ("TopEdge+WheelDown", "上边缘滚轮下"),
            ("LeftEdge+WheelUp", "左边缘滚轮上"),
            ("LeftEdge+WheelDown", "左边缘滚轮下"),
            ("TopEdge+Middle+Click", "上边缘中键单击"),
            ("Middle+Click", "中键单击"),
        ];
        let active_builtin_count = Self::active_builtin_command_count();
        let builtin_card_sub = format!("截图/锁屏等 {active_builtin_count} 项");
        let action_cards: &[(i64, &'static str, &'static str, &str)] = &[
            (2, "sparkles", "内置功能", builtin_card_sub.as_str()),
            (0, "keyboard", "模拟快捷键", "发送按键或组合键"),
            (3, "app-window", "启动应用", "打开或切换软件"),
            (4, "terminal", "终端命令", "PowerShell / CMD"),
            (1, "code", "Lua 脚本", "自定义本地自动化"),
            (5, "ban", "禁用 / 无动作", "屏蔽当前软件中的全局同名手势"),
        ];

        let overlay_backdrop = pal.modal_scrim;

        Some(
            div()
                .id("gst-editor-modal-backdrop")
                .absolute()
                .inset_0()
                .bg(overlay_backdrop)
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        let rec = this
                            .ui_flags
                            .get("gst_screen_recording")
                            .copied()
                            .unwrap_or(false);
                        if !rec {
                            this.close_gesture_editor(cx);
                        }
                    }),
                )
                .child(
                    v_flex()
                        .id("gst-editor-modal-card")
                        .w(px(modal_w))
                        .max_w(px(740.0))
                        .max_h(px(modal_max_h))
                        .rounded(px(R_OVERLAY))
                        .bg(pal.overlay_bg)
                        .border_1()
                        .border_color(if is_screen_recording {
                            pal.accent
                        } else {
                            pal.overlay_border
                        })
                        .shadow(floating_shadows(pal.dark))
                        .overflow_hidden()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        // ── 固定顶栏：身份标题 + 作用域与当前轨迹标签 + 关闭按钮 ──
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .px(px(18.0))
                                .py(px(13.0))
                                .border_b_1()
                                .border_color(pal.divider)
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(10.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .size(px(30.0))
                                                .flex_shrink_0()
                                                .rounded(px(8.0))
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    lucide_svg("mouse", 15.0)
                                                        .text_color(pal.accent_text),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(if is_edit {
                                                    "编辑手势规则"
                                                } else {
                                                    "新建手势规则"
                                                }),
                                        )
                                        .child(micro_tag(
                                            gesture_profile_display_name(&active_profile_name),
                                            false,
                                            pal,
                                        ))
                                        .when(!prev_pfx.is_empty(), |r| {
                                            r.child(micro_tag(prev_pfx.clone(), false, pal))
                                        })
                                        .when(!cur_code_preview.trim().is_empty(), |r| {
                                            r.child(micro_tag(prev_track.clone(), true, pal))
                                        }),
                                )
                                .child(
                                    icon_button("gst-ed-cancel", "x", "关闭 (Esc)", 28.0)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_gesture_editor(cx);
                                        })),
                                ),
                        )
                        // ── 独立垂直平滑滚轴正文区（永不裁切、列表位置丝毫不受影响） ──
                        .child(
                            v_flex()
                                .id("gst-editor-modal-body")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .p(px(18.0))
                                .gap(px(14.0))
                                // ── 第 1 步：手势轨迹绘制与实时动态预览舞台 ──
                                .child(
                                    div()
                                        .w_full()
                                        .flex_shrink_0()
                                        .p(px(13.0))
                                        .rounded(px(10.0))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(if is_screen_recording {
                                            pal.accent
                                        } else {
                                            pal.border_hairline
                                        })
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row().items_center())
                                        .gap(px(14.0))
                                        // 左侧：192×100 GPU 演播室动态手势预览舞台
                                        .child(render_gesture_stroke_preview(
                                            SharedString::from(format!(
                                                "gst-ed-stage-{}",
                                                cur_code_preview
                                            )),
                                            &cur_code_preview,
                                            GesturePreviewOptions {
                                                width: 192.0,
                                                height: 100.0,
                                                animate: true,
                                                dimmed: false,
                                                highlighted: is_screen_recording,
                                                show_studio_grid: true,
                                            },
                                            pal,
                                        ))
                                        // 右侧：屏幕直接绘制主控区
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .child(
                                                    v_flex()
                                                        .gap(px(3.0))
                                                        .child(
                                                            h_flex()
                                                                .gap(px(8.0))
                                                                .items_center()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(pal.text_primary)
                                                                        .child("1. 录制手势轨迹"),
                                                                )
                                                                .when(is_screen_recording, |r| {
                                                                    r.child(pulsing_status_pill(
                                                                        "gst-scr-rec-pill",
                                                                        pal.accent,
                                                                        "等待屏幕绘制",
                                                                        pal,
                                                                    ))
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .line_height(px(18.0))
                                                                .text_color(pal.text_muted)
                                                                .child(if is_screen_recording {
                                                                    "请在屏幕任意位置按住右键/中键/侧键划出轨迹，或贴近四条屏幕边缘滚动滚轮/单击（按 Esc 取消）"
                                                                } else {
                                                                    "点击下方按钮后，可在屏幕任意位置或四条边缘直接划出轨迹录入"
                                                                }),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap(px(8.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .child(if is_screen_recording {
                                                            std_button(
                                                                "gst-cancel-screen-rec",
                                                                "取消屏幕录制 (Esc)",
                                                                BTN_H_STANDARD,
                                                            )
                                                            .outline()
                                                            .icon(t3k_btn_icon("x"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.ui_flags.insert(
                                                                    "gst_screen_recording".into(),
                                                                    false,
                                                                );
                                                                if is_ipc_connected() {
                                                                    call_rpc_fire_and_forget(
                                                                        "settings",
                                                                        "gesture.cancelScreenRecord",
                                                                        json!({}),
                                                                    );
                                                                }
                                                                cx.notify();
                                                            }))
                                                        } else {
                                                            std_button(
                                                                "gst-start-screen-rec",
                                                                "在屏幕上直接绘制手势",
                                                                BTN_H_STANDARD,
                                                            )
                                                            .primary()
                                                            .icon(t3k_btn_icon("mouse"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if !is_ipc_connected() {
                                                                    this.toast_text = Some((
                                                                        "请从主程序启动以使用屏幕原生手势录制；当前可展开下方手动微调".into(),
                                                                        true,
                                                                    ));
                                                                    this.ui_flags.insert(
                                                                        "gst_manual_tweak_open".into(),
                                                                        true,
                                                                    );
                                                                    cx.notify();
                                                                    return;
                                                                }
                                                                this.ui_flags.insert(
                                                                    "gst_screen_recording".into(),
                                                                    true,
                                                                );
                                                                call_rpc_fire_and_forget(
                                                                    "settings",
                                                                    "gesture.startScreenRecord",
                                                                    json!({}),
                                                                );
                                                                this.toast_text = Some((
                                                                    "已开启屏幕录制：请直接在屏幕任意位置或边缘划出手势 / 滚轮（Esc 取消）".into(),
                                                                    false,
                                                                ));
                                                                cx.notify();
                                                            }))
                                                        })
                                                        .child(
                                                            std_button(
                                                                "gst-toggle-manual-tweak",
                                                                if manual_tweak_open {
                                                                    "收起手动微调"
                                                                } else {
                                                                    "手动微调按键 / 边缘 / 方向"
                                                                },
                                                                BTN_H_STANDARD,
                                                            )
                                                            .ghost()
                                                            .icon(t3k_btn_icon(if manual_tweak_open {
                                                                "chevron-up"
                                                            } else {
                                                                "sliders-horizontal"
                                                            }))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                let cur = this
                                                                    .ui_flags
                                                                    .get("gst_manual_tweak_open")
                                                                    .copied()
                                                                    .unwrap_or(false);
                                                                this.ui_flags.insert(
                                                                    "gst_manual_tweak_open".into(),
                                                                    !cur,
                                                                );
                                                                cx.notify();
                                                            })),
                                                        ),
                                                ),
                                        ),
                                )
                                // 冲突 / 前缀冲突实时告警横幅
                                .when_some(exact_conflict, |box_c, conflict_name| {
                                    box_c.child(
                                        div().flex_shrink_0().child(notice_banner(
                                            "circle-alert",
                                            pal.danger,
                                            format!("手势轨迹冲突：与现有规则「{conflict_name}」完全重合"),
                                            "继续保存将覆盖该条同名轨迹的映射；如不希望覆盖，请重新在屏幕绘制或微调触发按键/边缘。",
                                            pal,
                                        )),
                                    )
                                })
                                .when(!prefix_conflicts.is_empty(), |box_c| {
                                    let joined = prefix_conflicts.join("、");
                                    box_c.child(
                                        div().flex_shrink_0().child(notice_banner(
                                            "info",
                                            pal.warning,
                                            "即时触发可能导致手势抢占",
                                            format!("与以下规则互为前缀且存在「即时触发」：{joined}。划出更长手势时可能会被短轨迹提前截断触发。"),
                                            pal,
                                        )),
                                    )
                                })
                                // 可折叠手动微调抽屉（默认收起，按需展开）
                                .when(manual_tweak_open, |box_c| {
                                    box_c.child(
                                        v_flex()
                                            .flex_shrink_0()
                                            .p(px(12.0))
                                            .rounded(px(9.0))
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(9.0))
                                            .child(
                                                h_flex()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child("触发前缀："),
                                                    )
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
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .items_center()
                                                    .children(dir_chips.iter().map(|(tok, lbl)| {
                                                        let cin = code_in_2.clone();
                                                        let t = *tok;
                                                        std_button(
                                                            SharedString::from(format!("gst-dir-{tok}")),
                                                            *lbl,
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            let cur = cin.read(cx).value().to_string();
                                                            match append_gesture_direction(&cur, t) {
                                                                Ok(next) => {
                                                                    cin.update(cx, |s, cx| s.set_value(next, window, cx));
                                                                }
                                                                Err(reason) => {
                                                                    this.toast_text = Some((reason.into(), true));
                                                                }
                                                            }
                                                            cx.notify();
                                                        }))
                                                    }))
                                                    .child(
                                                        std_button("gst-dir-pop", "退格", BTN_H_COMPACT)
                                                            .outline()
                                                            .icon(t3k_btn_icon("rotate-ccw"))
                                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                                let cur = code_in_pop.read(cx).value().to_string();
                                                                let next = pop_gesture_direction(&cur);
                                                                code_in_pop.update(cx, |s, cx| s.set_value(next, window, cx));
                                                                cx.notify();
                                                            })),
                                                    )
                                                    .child(
                                                        std_button("gst-dir-clear", "清空", BTN_H_COMPACT)
                                                            .ghost()
                                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                                code_in_3.update(cx, |s, cx| s.set_value("", window, cx));
                                                                cx.notify();
                                                            })),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child("常用边缘预设："),
                                                    )
                                                    .children(trigger_presets.iter().enumerate().map(|(pi, (pcode, plbl))| {
                                                        let cin = code_in_preset.clone();
                                                        let pc = (*pcode).to_string();
                                                        std_button(
                                                            SharedString::from(format!("gst-tpre-{pi}")),
                                                            *plbl,
                                                            BTN_H_COMPACT,
                                                        )
                                                        .ghost()
                                                        .on_click(cx.listener(move |_, _, window, cx| {
                                                            cin.update(cx, |s, cx| s.set_value(pc.clone(), window, cx));
                                                            cx.notify();
                                                        }))
                                                    })),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child("原始编码："),
                                                    )
                                                    .child(div().flex_1().child(Input::new(&gst_code_inp).cleanable(true)))
                                                    .when(!track_segs.is_empty(), |r| {
                                                        r.child(micro_tag(format!("{}/8 段", track_segs.len()), false, pal))
                                                    }),
                                            ),
                                    )
                                })
                                // ── 第 2 步：选择要执行的动作（6 张可视化动作类型卡 + 对应参数面板） ──
                                .child(
                                    v_flex()
                                        .flex_shrink_0()
                                        .gap(px(10.0))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child("2. 选择要执行的动作"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child("先选动作类型，下方配置具体内容"),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .gap(px(8.0))
                                                .children(action_cards.chunks(if is_narrow { 2 } else { 3 }).map(|row| {
                                                    h_flex().w_full().gap(px(8.0)).children(row.iter().map(|(tid, icon_name, title, sub)| {
                                                        let active = cur_atype == *tid;
                                                        let next_t = *tid;
                                                        v_flex()
                                                            .id(SharedString::from(format!("gst-at-{tid}")))
                                                            .flex_1()
                                                            .min_w_0()
                                                            .px(px(10.0))
                                                            .py(px(9.0))
                                                            .gap(px(4.0))
                                                            .rounded(px(10.0))
                                                            .cursor_pointer()
                                                            .border_1()
                                                            .border_color(if active {
                                                                pal.accent_border
                                                            } else {
                                                                pal.border_hairline
                                                            })
                                                            .bg(if active {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.surface_bg
                                                            })
                                                            .hover(move |s| {
                                                                if active {
                                                                    s
                                                                } else {
                                                                    s.bg(pal.wash).border_color(pal.border_subtle)
                                                                }
                                                            })
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.gesture_edit_action_type = next_t;
                                                                cx.notify();
                                                            }))
                                                            .child(
                                                                h_flex()
                                                                    .items_center()
                                                                    .justify_between()
                                                                    .gap(px(6.0))
                                                                    .child(
                                                                        div()
                                                                            .size(px(26.0))
                                                                            .rounded(px(7.0))
                                                                            .bg(if active {
                                                                                pal.accent
                                                                            } else {
                                                                                pal.wash
                                                                            })
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .child(
                                                                                lucide_svg(icon_name, 14.0).text_color(
                                                                                    if active {
                                                                                        pal.on_accent
                                                                                    } else {
                                                                                        pal.text_secondary
                                                                                    },
                                                                                ),
                                                                            ),
                                                                    )
                                                                    .when(active, |r| {
                                                                        r.child(
                                                                            div()
                                                                                .size(px(16.0))
                                                                                .rounded_full()
                                                                                .bg(pal.accent)
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .child(
                                                                                    lucide_svg("check", 10.5)
                                                                                        .text_color(pal.on_accent),
                                                                                ),
                                                                        )
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(if active {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .truncate()
                                                                    .child(*title),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .truncate()
                                                                    .child((*sub).to_string()),
                                                            )
                                                    }))
                                                })),
                                        )
                                        // 6 类动作完整参数区
                                        .child(match cur_atype {
                                            0 => {
                                                let quick_ks: &[&'static str] = &[
                                                    "Alt+Left", "Alt+Right", "Ctrl+W", "Ctrl+Shift+T",
                                                    "Ctrl+T", "Ctrl+C", "Ctrl+V", "Win+D", "Win+Tab", "Alt+F4",
                                                ];
                                                v_flex()
                                                    .gap(px(8.0))
                                                    .child(
                                                        h_flex()
                                                            .gap(px(8.0))
                                                            .items_center()
                                                            .child(div().flex_1().child(Input::new(&gst_ks_inp).cleanable(true)))
                                                            .child(
                                                                std_button(
                                                                    "gst-rec-hk",
                                                                    if hk_recording_gst { "请按键... (Esc取消)" } else { "录制按键" },
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .when(hk_recording_gst, |b| b.primary())
                                                                .when(!hk_recording_gst, |b| b.outline())
                                                                .icon(t3k_btn_icon("keyboard"))
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    if this.inline_hotkey_target.as_deref() == Some("gst-hotkey") {
                                                                        this.cancel_hotkey_recording(cx);
                                                                    } else {
                                                                        this.begin_inline_hotkey_recording("gst-hotkey", true, cx);
                                                                    }
                                                                })),
                                                            ),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .gap(px(5.0))
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child("常用快捷预设（点击一键填入）："),
                                                            )
                                                            .child(
                                                                h_flex()
                                                                    .gap(px(6.0))
                                                                    .flex_wrap()
                                                                    .children(quick_ks.iter().enumerate().map(|(ki, k)| {
                                                                        let ksin = ks_in_quick.clone();
                                                                        let ks_val = (*k).to_string();
                                                                        clickable_kbd_preset_pill(
                                                                            SharedString::from(format!("gst-qks-{ki}")),
                                                                            k,
                                                                            false,
                                                                            pal,
                                                                        )
                                                                        .on_click(cx.listener(move |_, _, window, cx| {
                                                                            ksin.update(cx, |s, cx| s.set_value(ks_val.clone(), window, cx));
                                                                            cx.notify();
                                                                        }))
                                                                    })),
                                                            ),
                                                    )
                                                    .into_any_element()
                                            }
                                            2 => v_flex()
                                                .gap(px(8.0))
                                                .when_some(gst_builtin_picker_el, |c, el| c.child(el))
                                                .when(cur_bcmd_id == 39 || cur_bcmd_id == 40, |c| {
                                                    c.child(div().w_full().child(Input::new(&gst_bparam_inp).cleanable(true)))
                                                })
                                                .into_any_element(),
                                            3 => {
                                                let run_modes: &[(&'static str, &'static str)] = &[
                                                    ("activate_or_run", "激活已有窗口或启动"),
                                                    ("toggle_or_run", "显隐切换（已前台则最小化）"),
                                                    ("always_new", "每次新建实例"),
                                                ];
                                                v_flex()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .when(is_narrow, |d| d.flex_col())
                                                            .when(!is_narrow, |d| d.flex_row())
                                                            .gap(px(8.0))
                                                            .child(div().flex_1().child(Input::new(&gst_ppath_inp).cleanable(true)))
                                                            .child(div().flex_1().child(Input::new(&gst_pargs_inp).cleanable(true))),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap(px(8.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child("窗口激活策略："),
                                                            )
                                                            .child(
                                                                segmented_track(pal).flex_wrap().children(run_modes.iter().map(|(mid, mlbl)| {
                                                                    let next_m = (*mid).to_string();
                                                                    segmented_item(
                                                                        SharedString::from(format!("gst-rmode-{mid}")),
                                                                        *mlbl,
                                                                        run_mode_now == *mid,
                                                                        24.0,
                                                                        pal,
                                                                    )
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.ui_strings.insert("gst_edit_run_mode".into(), next_m.clone());
                                                                        cx.notify();
                                                                    }))
                                                                })),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .when(is_narrow, |d| d.flex_col())
                                                            .when(!is_narrow, |d| d.flex_row())
                                                            .gap(px(8.0))
                                                            .child(div().flex_1().child(Input::new(&gst_match_cmd_inp).cleanable(true)))
                                                            .child(div().flex_1().child(Input::new(&gst_match_title_inp).cleanable(true))),
                                                    )
                                                    .into_any_element()
                                            }
                                            4 => {
                                                let win_styles: &[(&'static str, &'static str)] = &[
                                                    ("keep_open", "执行后保持窗口 (可留空命令)"),
                                                    ("normal", "正常窗口执行完关闭"),
                                                    ("hidden", "后台静默隐藏"),
                                                ];
                                                let wd_modes: &[(&'static str, &'static str)] = &[
                                                    ("context_window", "当前窗口目录"),
                                                    ("custom", "自定义工作目录"),
                                                    ("user_home", "用户主目录"),
                                                ];
                                                let vars: &[(&'static str, &'static str)] = &[
                                                    ("{{dir}}", "当前目录"),
                                                    ("{{file}}", "选中文件"),
                                                    ("{{title}}", "窗口标题"),
                                                    ("{{exe}}", "进程路径"),
                                                    ("{{clipboard}}", "剪贴板"),
                                                ];
                                                v_flex()
                                                    .gap(px(8.0))
                                                    .child(
                                                        h_flex()
                                                            .gap(px(6.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child("一键模板："),
                                                            )
                                                            .children([
                                                                ("open_wt", "在此打开终端", "powershell", "keep_open", "context_window", true, ""),
                                                                ("open_cmd", "在此打开 CMD", "cmd", "keep_open", "context_window", false, ""),
                                                                ("copy_dir", "复制当前目录路径", "powershell", "hidden", "context_window", false, "Set-Clipboard -Value '{{dir}}'"),
                                                            ].into_iter().map(|(tid, tlbl, t_sh, t_st, t_wd, t_wt, t_cmd)| {
                                                                let sc = scmd_in_tpl.clone();
                                                                let ni = name_in_tpl.clone();
                                                                std_button(
                                                                    SharedString::from(format!("gst-sh-tpl-{tid}")),
                                                                    tlbl,
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .outline()
                                                                .icon(t3k_btn_icon("terminal"))
                                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                                    this.ui_strings.insert("gst_edit_shell_type".into(), t_sh.into());
                                                                    this.ui_strings.insert("gst_edit_shell_style".into(), t_st.into());
                                                                    this.ui_strings.insert("gst_edit_shell_wdmode".into(), t_wd.into());
                                                                    this.ui_flags.insert("gst_edit_shell_wt".into(), t_wt);
                                                                    this.ui_flags.insert("gst_edit_shell_admin".into(), false);
                                                                    sc.update(cx, |s, cx| s.set_value(t_cmd, window, cx));
                                                                    if ni.read(cx).value().trim().is_empty() {
                                                                        ni.update(cx, |s, cx| s.set_value(tlbl, window, cx));
                                                                    }
                                                                    this.toast_text = Some((format!("已套用 Shell 模板：{tlbl}"), false));
                                                                    cx.notify();
                                                                }))
                                                            })),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap(px(8.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(
                                                                segmented_track(pal).children(["powershell", "cmd", "pwsh"].into_iter().map(|sh| {
                                                                    let next_sh = sh.to_string();
                                                                    segmented_item(
                                                                        SharedString::from(format!("gst-sh-eng-{sh}")),
                                                                        sh,
                                                                        shell_type_now == sh,
                                                                        24.0,
                                                                        pal,
                                                                    )
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.ui_strings.insert("gst_edit_shell_type".into(), next_sh.clone());
                                                                        cx.notify();
                                                                    }))
                                                                })),
                                                            )
                                                            .child(
                                                                segmented_track(pal).flex_wrap().children(win_styles.iter().map(|(st_id, st_lbl)| {
                                                                    let next_st = (*st_id).to_string();
                                                                    segmented_item(
                                                                        SharedString::from(format!("gst-sh-sty-{st_id}")),
                                                                        *st_lbl,
                                                                        shell_style_now == *st_id,
                                                                        24.0,
                                                                        pal,
                                                                    )
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.ui_strings.insert("gst_edit_shell_style".into(), next_st.clone());
                                                                        cx.notify();
                                                                    }))
                                                                })),
                                                            ),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap(px(8.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(
                                                                segmented_track(pal).children(wd_modes.iter().map(|(wm_id, wm_lbl)| {
                                                                    let next_wm = (*wm_id).to_string();
                                                                    segmented_item(
                                                                        SharedString::from(format!("gst-sh-wdm-{wm_id}")),
                                                                        *wm_lbl,
                                                                        shell_wdmode_now == *wm_id,
                                                                        24.0,
                                                                        pal,
                                                                    )
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.ui_strings.insert("gst_edit_shell_wdmode".into(), next_wm.clone());
                                                                        cx.notify();
                                                                    }))
                                                                })),
                                                            )
                                                            .when(shell_wdmode_now == "custom", |r| {
                                                                r.child(div().flex_1().min_w(px(200.0)).child(Input::new(&gst_sdir_inp).cleanable(true)))
                                                            }),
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
                                                                        Switch::new("gst-sh-wt-sw")
                                                                            .checked(shell_use_wt_now)
                                                                            .on_change(cx.listener(|this, v, _, cx| {
                                                                                this.ui_flags.insert("gst_edit_shell_wt".into(), *v);
                                                                                cx.notify();
                                                                            })),
                                                                    )
                                                                    .child(div().text_size(px(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child("优先在 Windows Terminal 中打开")),
                                                            )
                                                            .child(
                                                                h_flex()
                                                                    .gap(px(6.0))
                                                                    .items_center()
                                                                    .child(
                                                                        Switch::new("gst-sh-admin-sw")
                                                                            .checked(shell_admin_now)
                                                                            .on_change(cx.listener(|this, v, _, cx| {
                                                                                this.ui_flags.insert("gst_edit_shell_admin".into(), *v);
                                                                                cx.notify();
                                                                            })),
                                                                    )
                                                                    .child(div().text_size(px(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child("以管理员权限运行 (UAC)")),
                                                            ),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap(px(5.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(div().text_size(px(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child("插入上下文变量："))
                                                            .children(vars.iter().enumerate().map(|(vi, (tok, vdesc))| {
                                                                let sc = scmd_in_var.clone();
                                                                let tok_s = *tok;
                                                                std_button(
                                                                    SharedString::from(format!("gst-sh-var-{vi}")),
                                                                    format!("{tok} {vdesc}"),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .outline()
                                                                .on_click(cx.listener(move |_, _, window, cx| {
                                                                    let cur = sc.read(cx).value().to_string();
                                                                    let next = if cur.is_empty() || cur.ends_with([' ', '\n', '\'']) {
                                                                        format!("{cur}{tok_s}")
                                                                    } else {
                                                                        format!("{cur} {tok_s}")
                                                                    };
                                                                    sc.update(cx, |s, cx| s.set_value(next, window, cx));
                                                                    cx.notify();
                                                                }))
                                                            })),
                                                    )
                                                    .child(Textarea::new(&gst_scmd_area))
                                                    .into_any_element()
                                            }
                                            5 => h_flex()
                                                .w_full()
                                                .p(px(12.0))
                                                .rounded(px(R_CARD))
                                                .bg(pal.surface_bg)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(10.0))
                                                .items_start()
                                                .child(
                                                    div()
                                                        .size(px(28.0))
                                                        .flex_shrink_0()
                                                        .rounded(px(7.0))
                                                        .bg(pal.wash)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(lucide_svg("ban", 14.5).text_color(pal.text_secondary)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child("禁用 / 无动作（无需填写额外参数）"),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .line_height(px(crate::typography::LH_CAPTION))
                                                                .text_color(pal.text_secondary)
                                                                .child("在当前应用配置下触发此手势时静默忽略，彻底屏蔽全局默认同名手势且不误弹右键菜单"),
                                                        ),
                                                )
                                                .into_any_element(),
                                            _ => v_flex()
                                                .gap(px(6.0))
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .flex_wrap()
                                                        .gap(px(6.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child("Lua 本地自动化脚本（可调用 t3k.* 全量宿主接口）"),
                                                        )
                                                        .child(micro_tag("保留完整 11 项宿主权限声明", true, pal)),
                                                )
                                                .child(Textarea::new(&gst_lua_area))
                                                .into_any_element(),
                                        }),
                                )
                                // ── 第 3 步：显示名称与备注（紧跟动作选择，随选定内置功能自动同步） ──
                                .child(
                                    v_flex()
                                        .flex_shrink_0()
                                        .gap(px(8.0))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child("3. 显示名称与备注"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child("将显示在手势列表与触发提示气泡中"),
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
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child("动作名称"),
                                                        )
                                                        .child(Input::new(&gst_name_inp).cleanable(true)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child("备注说明（可选）"),
                                                        )
                                                        .child(Input::new(&gst_desc_inp).cleanable(true)),
                                                ),
                                        ),
                                )
                                // ── 可折叠高级执行选项（配白话场景解释，新手零打扰） ──
                                .child(
                                    v_flex()
                                        .flex_shrink_0()
                                        .w_full()
                                        .rounded(px(10.0))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .overflow_hidden()
                                        .child(
                                            h_flex()
                                                .id("gst-ed-adv-toggle")
                                                .px(px(13.0))
                                                .py(px(10.0))
                                                .cursor_pointer()
                                                .items_center()
                                                .justify_between()
                                                .hover(move |s| s.bg(pal.wash))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let next = !*this
                                                        .ui_flags
                                                        .get("gst_ed_adv_open")
                                                        .unwrap_or(&false);
                                                    this.ui_flags.insert("gst_ed_adv_open".into(), next);
                                                    cx.notify();
                                                }))
                                                .child(
                                                    h_flex()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("sliders-horizontal", 14.0)
                                                                .text_color(pal.text_muted),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child("高级执行选项"),
                                                        )
                                                        .when(active_adv_count > 0, |r| {
                                                            r.child(micro_tag(
                                                                format!("已开启 {active_adv_count} 项"),
                                                                true,
                                                                pal,
                                                            ))
                                                        }),
                                                )
                                                .child(
                                                    lucide_svg(
                                                        if adv_opts_open { "chevron-up" } else { "chevron-down" },
                                                        14.5,
                                                    )
                                                    .text_color(pal.text_muted),
                                                ),
                                        )
                                        .when(adv_opts_open, |box_c| {
                                            box_c
                                                .child(flat_divider(pal))
                                                .child(
                                                    v_flex()
                                                        .p(px(12.0))
                                                        .gap(px(10.0))
                                                        .child(
                                                            h_flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(12.0))
                                                                .child(
                                                                    v_flex()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .gap(px(2.0))
                                                                        .child(
                                                                            h_flex()
                                                                                .gap(px(6.0))
                                                                                .items_center()
                                                                                .child(
                                                                                    lucide_svg("zap", 13.5)
                                                                                        .text_color(pal.warning),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                                        .text_color(pal.text_primary)
                                                                                        .child("即时触发（不松手立即生效）"),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                                .text_color(pal.text_muted)
                                                                                .child("划完轨迹瞬间即执行，适合音量调节、连续切歌或快速切窗；开启后请避免与更长手势重叠"),
                                                                        ),
                                                                )
                                                                .child(
                                                                    Switch::new("gst-ed-instant")
                                                                        .checked(self.gesture_edit_instant)
                                                                        .on_change(cx.listener(|this, v, _, cx| {
                                                                            this.gesture_edit_instant = *v;
                                                                            cx.notify();
                                                                        })),
                                                                ),
                                                        )
                                                        .child(flat_divider(pal))
                                                        .child(
                                                            h_flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(12.0))
                                                                .child(
                                                                    v_flex()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .gap(px(2.0))
                                                                        .child(
                                                                            h_flex()
                                                                                .gap(px(6.0))
                                                                                .items_center()
                                                                                .child(
                                                                                    lucide_svg("volume-x", 13.5)
                                                                                        .text_color(pal.text_muted),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                                        .text_color(pal.text_primary)
                                                                                        .child("静默执行不弹提示"),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                                .text_color(pal.text_muted)
                                                                                .child("触发该手势时不显示屏幕中央的动作名称气泡，保持专注零打扰"),
                                                                        ),
                                                                )
                                                                .child(
                                                                    Switch::new("gst-ed-silent")
                                                                        .checked(self.gesture_edit_silent)
                                                                        .on_change(cx.listener(|this, v, _, cx| {
                                                                            this.gesture_edit_silent = *v;
                                                                            cx.notify();
                                                                        })),
                                                                ),
                                                        ),
                                                )
                                        }),
                                ),
                        )
                        // ── 固定底栏：清爽保存说明 + 取消 & 保存按钮 ──
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .px(px(18.0))
                                .py(px(12.0))
                                .bg(pal.surface_bg)
                                .border_t_1()
                                .border_color(pal.divider)
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child("保存后将自动启用该手势所需的鼠标按键或屏幕边缘触发方式"),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(
                                            std_button("gst-ed-footer-cancel", "取消", BTN_H_STANDARD)
                                                .outline()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.close_gesture_editor(cx);
                                                })),
                                        )
                                        .child(
                                            std_button(
                                                "gst-ed-save",
                                                if is_edit { "保存修改" } else { "添加到当前配置" },
                                                BTN_H_STANDARD,
                                            )
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let code = code_in_save.read(cx).value().trim().to_string();
                                                if code.is_empty() {
                                                    this.toast_text = Some((
                                                        "请先在屏幕绘制或输入手势轨迹编码（如 D-R / Middle+L）".into(),
                                                        true,
                                                    ));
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
                                                            this.toast_text = Some((
                                                                "请填写或录制要模拟发送的快捷键组合".into(),
                                                                true,
                                                            ));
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
                                                        let nm = if raw_name.is_empty() {
                                                            "Lua 自动化脚本".to_string()
                                                        } else {
                                                            raw_name
                                                        };
                                                        let perms = this
                                                            .ui_values
                                                            .get("gst_edit_lua_perms")
                                                            .and_then(Value::as_array)
                                                            .filter(|a| !a.is_empty())
                                                            .cloned()
                                                            .map(Value::Array)
                                                            .unwrap_or_else(|| json!(DEFAULT_LUA_PERMISSIONS));
                                                        json!({
                                                            "type": 1,
                                                            "name": nm,
                                                            "description": desc,
                                                            "luaScript": lua,
                                                            "permissions": perms,
                                                        })
                                                    }
                                                    2 => {
                                                        let b_str = bcmd_in_save.read(cx).value().trim().to_string();
                                                        let Ok(b_idx) = b_str.parse::<i64>() else {
                                                            this.toast_text = Some((
                                                                format!("请选择或输入有效的内置命令编号（0-{MAX_BUILTIN_COMMAND_ID}）"),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        };
                                                        if !(0..=MAX_BUILTIN_COMMAND_ID).contains(&b_idx) {
                                                            this.toast_text = Some((
                                                                format!("内置命令编号超出合法范围（0-{MAX_BUILTIN_COMMAND_ID}）"),
                                                                true,
                                                            ));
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
                                                        let mcmd = mcmd_in_save.read(cx).value().trim().to_string();
                                                        let mtitle = mtitle_in_save.read(cx).value().trim().to_string();
                                                        let rmode = this
                                                            .ui_strings
                                                            .get("gst_edit_run_mode")
                                                            .cloned()
                                                            .unwrap_or_else(|| "always_new".to_string());
                                                        let nm = if raw_name.is_empty() { ppath.clone() } else { raw_name };
                                                        let mut obj = json!({
                                                            "type": 3,
                                                            "name": nm,
                                                            "description": desc,
                                                            "programPath": ppath,
                                                            "programArgs": pargs,
                                                            "runMode": rmode,
                                                        });
                                                        if let Some(m) = obj.as_object_mut() {
                                                            if !mcmd.is_empty() {
                                                                m.insert("matchCmdLine".into(), json!(mcmd));
                                                            }
                                                            if !mtitle.is_empty() {
                                                                m.insert("matchTitle".into(), json!(mtitle));
                                                            }
                                                        }
                                                        obj
                                                    }
                                                    5 => {
                                                        let nm = if raw_name.is_empty() {
                                                            "禁用此手势".to_string()
                                                        } else {
                                                            raw_name
                                                        };
                                                        json!({
                                                            "type": 5,
                                                            "name": nm,
                                                            "description": desc,
                                                        })
                                                    }
                                                    _ => {
                                                        let scmd = scmd_in_save.read(cx).value().trim().to_string();
                                                        let stype = this
                                                            .ui_strings
                                                            .get("gst_edit_shell_type")
                                                            .cloned()
                                                            .unwrap_or_else(|| "powershell".to_string());
                                                        let sstyle = this
                                                            .ui_strings
                                                            .get("gst_edit_shell_style")
                                                            .cloned()
                                                            .unwrap_or_else(|| "keep_open".to_string());
                                                        let swdmode = this
                                                            .ui_strings
                                                            .get("gst_edit_shell_wdmode")
                                                            .cloned()
                                                            .unwrap_or_else(|| "context_window".to_string());
                                                        let sdir = sdir_in_save.read(cx).value().trim().to_string();
                                                        let swt = *this.ui_flags.get("gst_edit_shell_wt").unwrap_or(&false);
                                                        let sadmin = *this.ui_flags.get("gst_edit_shell_admin").unwrap_or(&false);
                                                        if scmd.is_empty() && sstyle != "keep_open" {
                                                            this.toast_text = Some((
                                                                "非保持窗口模式下请填写要执行的 Shell 命令（或切换为 keep_open 直接打开终端）".into(),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        let nm = if raw_name.is_empty() {
                                                            if scmd.is_empty() {
                                                                format!("打开 {stype} 终端")
                                                            } else {
                                                                "Shell 命令".to_string()
                                                            }
                                                        } else {
                                                            raw_name
                                                        };
                                                        let mut obj = json!({
                                                            "type": 4,
                                                            "name": nm,
                                                            "description": desc,
                                                            "shellType": stype,
                                                            "shellCommand": scmd,
                                                            "shellWorkingDirMode": swdmode,
                                                            "shellWindowStyle": sstyle,
                                                            "shellRunAsAdmin": sadmin,
                                                            "shellUseWindowsTerminal": swt,
                                                        });
                                                        if !sdir.is_empty() {
                                                            if let Some(m) = obj.as_object_mut() {
                                                                m.insert("shellWorkingDir".into(), json!(sdir));
                                                            }
                                                        }
                                                        obj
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

                                                let next_triggers = if keep_enabled {
                                                    ensure_trigger_enabled_for_code(&triggers_for_save, &code)
                                                } else {
                                                    triggers_for_save.clone()
                                                };

                                                this.close_gesture_editor(cx);
                                                this.invoke_host_action_and_refresh(
                                                    "gesture.updateProfile",
                                                    json!({
                                                        "name": prof_name_for_save,
                                                        "mappings": next_mappings,
                                                        "triggerStates": next_triggers,
                                                    }),
                                                    "已保存手势映射规则并自动启用对应触发源",
                                                    "gesture",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// 确保手势编辑器全部 13 个输入控件已初始化（防止首次打开设置即点击编辑时漏回填）
    fn ensure_gesture_editor_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let single_line: [(&str, &str); 11] = [
            ("gst-edit-code", "手势编码（如 D-R / Middle+L / LeftEdge+WheelUp）"),
            ("gst-edit-name", "动作显示名称（如 关闭标签页 / 区域截图）"),
            ("gst-edit-desc", "动作说明备注（可选）"),
            ("gst-edit-keystroke", "组合键（如 Alt+Left / Ctrl+W / Win+Tab）"),
            ("gst-edit-builtin-cmd", "请选择下方内置功能"),
            ("gst-edit-builtin-param", "可选参数（分屏布局名称或工作区 ID）"),
            ("gst-edit-prog-path", "程序路径或命令（如 notepad.exe / C:\\...）"),
            ("gst-edit-prog-args", "启动参数（可选）"),
            ("gst-edit-match-cmdline", "可选命令行 / Profile 匹配关键字（激活/切换模式按命令行精确区分多实例）"),
            ("gst-edit-match-title", "可选窗口标题匹配关键字（激活/切换模式优先匹配含该标题的窗口）"),
            ("gst-edit-shell-workdir", "自定义工作目录（如 D:\\Projects，支持 {{dir}}）"),
        ];
        for (k, ph) in single_line {
            let _ = self.get_or_create_input(k, ph, window, cx);
        }
        let _ = self.get_or_create_textarea(
            "gst-edit-shell-cmd-area",
            "多行 Shell 命令（支持 {{dir}} / {{file}} / {{title}} / {{exe}} / {{clipboard}}；keep_open 模式下可留空直接打开终端）",
            3,
            8,
            window,
            cx,
        );
        let _ = self.get_or_create_textarea(
            "gst-edit-lua-area",
            "-- Lua 本地自动化脚本示例\nt3k.toast('Hello from Tools3000!')",
            4,
            12,
            window,
            cx,
        );
    }

    /// 打开「新建手势」居中弹窗并清空全部编辑器草稿字段
    fn open_new_gesture_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_gesture_editor_inputs(window, cx);
        let inputs_clear = [
            "gst-edit-code",
            "gst-edit-name",
            "gst-edit-desc",
            "gst-edit-keystroke",
            "gst-edit-builtin-param",
            "gst-edit-prog-path",
            "gst-edit-prog-args",
            "gst-edit-match-cmdline",
            "gst-edit-match-title",
            "gst-edit-shell-workdir",
            "gst-edit-shell-cmd-area",
            "gst-edit-lua-area",
            "gst-bcmd-search",
        ];
        for key in inputs_clear {
            if let Some(inp) = self.text_inputs.get(key).cloned() {
                inp.update(cx, |s, cx| s.set_value("", window, cx));
            }
        }
        if let Some(bcmd) = self.text_inputs.get("gst-edit-builtin-cmd").cloned() {
            bcmd.update(cx, |s, cx| s.set_value("10", window, cx));
        }
        self.gesture_editing_idx = None;
        self.gesture_edit_action_type = 2;
        self.gesture_edit_instant = false;
        self.gesture_edit_silent = false;
        self.ui_flags.insert("gst_screen_recording".into(), false);
        self.ui_flags.insert("gst_manual_tweak_open".into(), false);
        self.ui_flags.insert("gst_ed_adv_open".into(), false);
        self.ui_flags.insert("gst_bcmd_picker_open".into(), true);
        self.ui_strings.insert("gst_bcmd_group".into(), "all".into());
        self.ui_strings.insert("gst_edit_run_mode".into(), "always_new".into());
        self.ui_strings.insert("gst_edit_shell_type".into(), "powershell".into());
        self.ui_strings.insert("gst_edit_shell_style".into(), "keep_open".into());
        self.ui_strings.insert("gst_edit_shell_wdmode".into(), "context_window".into());
        self.ui_flags.insert("gst_edit_shell_wt".into(), false);
        self.ui_flags.insert("gst_edit_shell_admin".into(), false);
        self.ui_values.insert("gst_edit_lua_perms".into(), json!(DEFAULT_LUA_PERMISSIONS));
        self.gesture_editor_open = true;
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "gesture.setRecordingMode",
                json!({ "recording": true }),
            );
        }
        cx.notify();
    }

    /// 打开「编辑手势」居中弹窗并无损回填 5 类动作全部字段（供行尾编辑按钮与整行双击复用）
    fn open_edit_gesture_editor(
        &mut self,
        orig_idx: usize,
        code_edit: String,
        action_edit: Value,
        instant: bool,
        silent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_gesture_editor_inputs(window, cx);
        self.gesture_editing_idx = Some(orig_idx);
        self.gesture_editor_open = true;
        self.ui_flags.insert("gst_screen_recording".into(), false);
        self.ui_flags.insert("gst_manual_tweak_open".into(), false);
        self.ui_flags.insert("gst_ed_adv_open".into(), instant || silent);
        self.ui_flags.insert("gst_bcmd_picker_open".into(), false);
        self.ui_strings.insert("gst_bcmd_group".into(), "all".into());
        if let Some(search_inp) = self.text_inputs.get("gst-bcmd-search").cloned() {
            search_inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.gesture_edit_action_type = action_edit.get("type").and_then(Value::as_i64).unwrap_or(0);
        self.gesture_edit_instant = instant;
        self.gesture_edit_silent = silent;

        let rmode = action_edit.get("runMode").and_then(Value::as_str).unwrap_or("always_new").to_string();
        let stype = action_edit.get("shellType").and_then(Value::as_str).unwrap_or("powershell").to_string();
        let sstyle = action_edit.get("shellWindowStyle").and_then(Value::as_str).unwrap_or("keep_open").to_string();
        let swdmode = action_edit.get("shellWorkingDirMode").and_then(Value::as_str).unwrap_or("context_window").to_string();
        let swt = action_edit.get("shellUseWindowsTerminal").and_then(Value::as_bool).unwrap_or(false);
        let sadmin = action_edit.get("shellRunAsAdmin").and_then(Value::as_bool).unwrap_or(false);
        let perms = action_edit
            .get("permissions")
            .filter(|v| v.is_array() && !v.as_array().unwrap().is_empty())
            .cloned()
            .unwrap_or_else(|| json!(DEFAULT_LUA_PERMISSIONS));
        self.ui_strings.insert("gst_edit_run_mode".into(), rmode);
        self.ui_strings.insert("gst_edit_shell_type".into(), stype);
        self.ui_strings.insert("gst_edit_shell_style".into(), sstyle);
        self.ui_strings.insert("gst_edit_shell_wdmode".into(), swdmode);
        self.ui_flags.insert("gst_edit_shell_wt".into(), swt);
        self.ui_flags.insert("gst_edit_shell_admin".into(), sadmin);
        self.ui_values.insert("gst_edit_lua_perms".into(), perms);

        let str_field = |k: &str| -> String {
            action_edit.get(k).and_then(Value::as_str).unwrap_or("").to_string()
        };
        let bcmd_str = action_edit
            .get("builtinCmd")
            .and_then(Value::as_i64)
            .map(|n| n.to_string())
            .unwrap_or_else(|| "10".to_string());
        let pairs: [(&str, String); 13] = [
            ("gst-edit-code", code_edit),
            ("gst-edit-name", str_field("name")),
            ("gst-edit-desc", str_field("description")),
            ("gst-edit-keystroke", str_field("keyStroke")),
            ("gst-edit-builtin-cmd", bcmd_str),
            ("gst-edit-builtin-param", str_field("builtinParam")),
            ("gst-edit-prog-path", str_field("programPath")),
            ("gst-edit-prog-args", str_field("programArgs")),
            ("gst-edit-match-cmdline", str_field("matchCmdLine")),
            ("gst-edit-match-title", str_field("matchTitle")),
            ("gst-edit-shell-workdir", str_field("shellWorkingDir")),
            ("gst-edit-shell-cmd-area", str_field("shellCommand")),
            ("gst-edit-lua-area", str_field("luaScript")),
        ];
        for (k, val) in pairs {
            if let Some(inp) = self.text_inputs.get(k).cloned() {
                inp.update(cx, |s, cx| s.set_value(val, window, cx));
            }
        }
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "gesture.setRecordingMode",
                json!({ "recording": true }),
            );
        }
        cx.notify();
    }

    /// 鼠标手势 Tab 3「防误触与兼容」专属补充卡片：VM/RDP 环境提示 + 内置 33 款 CAD/EDA/3D 右键避让名单
    fn render_gesture_algorithm_cards(
        &mut self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let gdom = self.domains.get("gesture");
        let detected_vm_or_rdp = gdom
            .and_then(|v| v.get("detectedVirtualOrRemoteEnv"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let pro_preset_apps: Vec<Value> = gdom
            .and_then(|v| v.get("proRightClickPresetApps"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        if !detected_vm_or_rdp && pro_preset_apps.is_empty() {
            return div().into_any_element();
        }

        let expanded = self.gesture_pro_apps_expanded;
        let pro_cnt = pro_preset_apps.len();
        v_flex()
            .gap(px(12.0))
            .when(detected_vm_or_rdp, |col| {
                col.child(notice_banner(
                    "monitor",
                    pal.accent,
                    "检测到虚拟机或远程桌面 (VM / RDP) 指针环境",
                    "已自动识别虚拟化或远程输入环境；若划动手势无响应，请在下方检查「虚拟机 / 远控鼠标事件策略」为自动或始终接受。",
                    pal,
                ))
            })
            .when(!pro_preset_apps.is_empty(), |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(15.0))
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
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(format!(
                                                    "内置专业 CAD / EDA / 3D 右键避让名单 ({pro_cnt} 款)"
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child("开启下方「CAD / 3D 专业软件自动让位右键」后，以下软件的原生右键旋转与建模菜单将零延迟直通"),
                                        ),
                                )
                                .child(
                                    lucide_svg(
                                        if expanded { "chevron-down" } else { "chevron-right" },
                                        15.0,
                                    )
                                    .text_color(pal.text_muted),
                                ),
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

    /// 鼠标手势 Tab 1「手势规则」世界级 Master-Detail 工作台：
    /// 左侧作用目标树（全局 / 免打扰禁用 / 指定应用 / 特殊区域）+ 右侧一体化目标头栏、紧凑触发药丸条与列对齐手势表
    fn render_gesture_rules_master_detail(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // 预先初始化本页输入控件（供新建/编辑手势与添加应用规则复用）
        let gst_search_inp = self.get_or_create_input(
            "gst-search-query",
            "搜索手势方向、动作名称或快捷键...",
            window,
            cx,
        );
        let gst_code_inp = self.get_or_create_input(
            "gst-edit-code",
            "手势编码（如 D-R / Middle+L / LeftEdge+WheelUp）",
            window,
            cx,
        );
        if let Some(captured) = self.ui_values.remove("gst_screen_record_captured") {
            if let Some(code_str) = captured
                .get("code")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let owned = code_str.to_string();
                gst_code_inp.update(cx, |s, cx| s.set_value(owned, window, cx));
                self.gesture_editor_open = true;
            }
        }
        let _ = self.get_or_create_input("gst-edit-name", "动作显示名称（如 关闭标签页 / 区域截图）", window, cx);
        let _ = self.get_or_create_input("gst-edit-desc", "动作说明备注（可选）", window, cx);
        let _ = self.get_or_create_input("gst-edit-keystroke", "组合键（如 Alt+Left / Ctrl+W / Win+Tab）", window, cx);
        let _ = self.get_or_create_input("gst-edit-builtin-cmd", "输入内置命令编号（0-56），或点击下方常用命令选择", window, cx);
        let _ = self.get_or_create_input("gst-edit-builtin-param", "可选命令参数（分屏布局 / 工作区 ID）", window, cx);
        let _ = self.get_or_create_input("gst-edit-prog-path", "程序路径或命令（如 notepad.exe / C:\\...）", window, cx);
        let _ = self.get_or_create_input("gst-edit-prog-args", "启动参数（可选）", window, cx);
        let _ = self.get_or_create_input("gst-edit-match-cmdline", "可选命令行 / Profile 匹配关键字", window, cx);
        let _ = self.get_or_create_input("gst-edit-match-title", "可选窗口标题匹配关键字", window, cx);
        let _ = self.get_or_create_input("gst-edit-shell-workdir", "自定义工作目录（如 D:\\Projects，支持 {{dir}}）", window, cx);
        let _ = self.get_or_create_textarea("gst-edit-shell-cmd-area", "多行 Shell 命令（支持 {{dir}} / {{file}} / {{title}} / {{exe}} / {{clipboard}}）", 3, 8, window, cx);
        let _ = self.get_or_create_textarea("gst-edit-lua-area", "-- Lua 本地自动化脚本示例\nt3k.toast('Hello from Tools3000!')", 4, 12, window, cx);

        let gst_scope_proc_inp = self.get_or_create_input(
            "gst-scope-proc",
            "目标进程名（如 chrome.exe / code.exe）",
            window,
            cx,
        );
        let gst_scope_cls_inp = self.get_or_create_input(
            "gst-scope-winclass",
            "可选窗口类名（如 CabinetWClass，留空则匹配该进程全部窗口）",
            window,
            cx,
        );
        let gst_scope_name_inp = self.get_or_create_input(
            "gst-scope-name",
            "显示名称（如 Google Chrome，可选）",
            window,
            cx,
        );

        let live_search = gst_search_inp.read(cx).value().to_string();
        if live_search != self.gesture_search_query {
            self.gesture_search_query = live_search;
        }

        let gdom = self.domains.get("gesture");
        let paused = gdom
            .and_then(|v| v.get("paused"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        // 统计任意 Profile 下的规则条数
        let profile_count_of = |profiles: &[Value], pname: &str| -> Option<usize> {
            profiles.iter().find_map(|p| {
                if p.get("name").and_then(Value::as_str) == Some(pname) {
                    Some(
                        p.get("mappings")
                            .and_then(Value::as_array)
                            .map(|a| a.len())
                            .unwrap_or(0),
                    )
                } else {
                    None
                }
            })
        };

        // 解析当前统一选中目标（"global" | "special:desktop" | "special:taskbar" | "profile:<name>" | "rule:<id>"）
        let mut selected_target = self
            .ui_strings
            .get("gst_selected_target")
            .cloned()
            .unwrap_or_else(|| "global".to_string());

        // 若选中的 rule 已被删除则安全回落到 global
        let selected_rule_pair: Option<(usize, Value)> = selected_target
            .strip_prefix("rule:")
            .and_then(|rid| {
                self.gesture_scope_rules
                    .iter()
                    .enumerate()
                    .find(|(_, r)| r.get("id").and_then(Value::as_str) == Some(rid))
                    .map(|(i, r)| (i, r.clone()))
            });
        if selected_target.starts_with("rule:") && selected_rule_pair.is_none() {
            selected_target = "global".to_string();
            self.ui_strings.insert("gst_selected_target".into(), "global".into());
        }

        // 计算目标标题、副标、图标、是否免打扰，以及绑定的 Profile 名
        let (target_title, target_subtitle, target_icon, is_disabled_target, target_profile_name) =
            if let Some((_, ref r)) = selected_rule_pair {
                let proc_n = r.get("processName").and_then(Value::as_str).unwrap_or("");
                let win_cls = r.get("windowClass").and_then(Value::as_str).unwrap_or("");
                let rname = r
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(if !proc_n.is_empty() { proc_n } else { win_cls });
                let eff = r.get("effect").and_then(Value::as_i64).unwrap_or(1);
                let prof_ref = r.get("profileName").and_then(Value::as_str).unwrap_or("");
                let sub = if !proc_n.is_empty() && !win_cls.is_empty() {
                    format!("{proc_n} · 窗口类 {win_cls}")
                } else if !proc_n.is_empty() {
                    proc_n.to_string()
                } else if !win_cls.is_empty() {
                    format!("窗口类 {win_cls}")
                } else {
                    "应用专属作用域规则".to_string()
                };
                let icon = if eff == 1 { "shield" } else { gesture_target_icon(proc_n) };
                let bound_prof = if !prof_ref.is_empty() {
                    prof_ref.to_string()
                } else {
                    format!("app_{}", normalize_exe_name(proc_n))
                };
                (rname.to_string(), sub, icon, eff == 1, bound_prof)
            } else if selected_target == "special:desktop" {
                (
                    "Windows 桌面".to_string(),
                    "光标位于桌面空白区域时独立生效（Progman / WorkerW）".to_string(),
                    "monitor",
                    false,
                    "special_desktop".to_string(),
                )
            } else if selected_target == "special:taskbar" {
                (
                    "Windows 任务栏".to_string(),
                    "光标位于任务栏区域时独立生效（Shell_TrayWnd）".to_string(),
                    "layout-grid",
                    false,
                    "special_taskbar".to_string(),
                )
            } else if let Some(pname) = selected_target.strip_prefix("profile:") {
                let sub = if pname == "browser" {
                    "在 Chrome / Edge / Firefox 等主流浏览器中自动优先匹配".to_string()
                } else {
                    format!("独立手势配置：{pname}")
                };
                (
                    gesture_profile_display_name(pname),
                    sub,
                    gesture_target_icon(pname),
                    false,
                    pname.to_string(),
                )
            } else {
                (
                    "全局默认".to_string(),
                    "对所有未单独配置专属规则的窗口默认生效".to_string(),
                    "globe",
                    false,
                    "default".to_string(),
                )
            };

        if !is_disabled_target && self.gesture_active_profile_name != target_profile_name {
            self.gesture_active_profile_name = target_profile_name.clone();
        }

        let active_profile = self
            .gesture_profiles
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some(target_profile_name.as_str()))
            .cloned();
        let active_profile_name = target_profile_name.clone();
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

        // 计算 17 项触发器启用数与边缘触发器启用数
        let total_enabled_triggers = GESTURE_TRIGGER_SPECS
            .iter()
            .filter(|(tid, _, _)| {
                resolve_trigger_effective_enabled(active_profile.as_ref(), tid, &mappings).0
            })
            .count();
        let enabled_edge_triggers = GESTURE_EDGE_TRIGGER_GROUPS
            .iter()
            .flat_map(|(_, items)| items.iter())
            .filter(|(tid, _)| {
                resolve_trigger_effective_enabled(active_profile.as_ref(), tid, &mappings).0
            })
            .count();
        let edge_triggers_open = *self.ui_flags.get("gst_edge_triggers_open").unwrap_or(&false);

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
                let (aname, abdg, adet) = format_gesture_action_summary(action, &self.domains);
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

        let running_procs = unique_running_processes(&self.open_windows);
        let rules_all = self.gesture_scope_rules.clone();
        let disabled_rules: Vec<(usize, Value)> = rules_all
            .iter()
            .enumerate()
            .filter(|(_, r)| r.get("effect").and_then(Value::as_i64).unwrap_or(1) == 1)
            .map(|(i, r)| (i, r.clone()))
            .collect();
        let custom_app_rules: Vec<(usize, Value)> = rules_all
            .iter()
            .enumerate()
            .filter(|(_, r)| r.get("effect").and_then(Value::as_i64).unwrap_or(1) != 1)
            .map(|(i, r)| (i, r.clone()))
            .collect();
        let has_browser_profile = profile_count_of(&self.gesture_profiles, "browser").is_some();
        let global_cnt = profile_count_of(&self.gesture_profiles, "default").unwrap_or(0);
        let browser_cnt = profile_count_of(&self.gesture_profiles, "browser").unwrap_or(0);
        let desktop_cnt = profile_count_of(&self.gesture_profiles, "special_desktop");
        let taskbar_cnt = profile_count_of(&self.gesture_profiles, "special_taskbar");

        let cat_specs: &[(&'static str, &'static str)] = &[
            ("all", "全部"),
            ("right", "右键"),
            ("middle", "中键"),
            ("xbutton", "侧键"),
            ("edge", "边缘"),
            ("wheel", "滚轮"),
        ];

        // ── 构建左侧「作用目标」导航树卡片 ──
        let nav_item = |id: SharedString,
                        icon: &'static str,
                        icon_color: gpui_kit::Hsla,
                        title: String,
                        sub: Option<String>,
                        badge: Option<String>,
                        active: bool| {
            h_flex()
                .id(id)
                .w_full()
                .min_w_0()
                .px(px(9.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .items_center()
                .justify_between()
                .gap(px(7.0))
                .when(active, |el| {
                    el.bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                })
                .when(!active, |el| {
                    el.border_1()
                        .border_color(gpui_kit::hsla(0.0, 0.0, 0.0, 0.0))
                        .hover(move |s| s.bg(pal.wash))
                })
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.0))
                        .items_center()
                        .child(
                            lucide_svg(icon, 14.0)
                                .flex_shrink_0()
                                .text_color(if active { pal.accent_text } else { icon_color }),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(crate::typography::TYPE_BODY))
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
                                        .child(title),
                                )
                                .when_some(sub, |col, s| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(s),
                                    )
                                }),
                        ),
                )
                .when_some(badge, |row, b| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(99.0))
                            .bg(if active { pal.surface_bg } else { pal.control_track })
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if active { pal.accent_text } else { pal.text_muted })
                            .child(b),
                    )
                })
        };

        let proc_in_open_dnd = gst_scope_proc_inp.clone();
        let cls_in_open_dnd = gst_scope_cls_inp.clone();
        let name_in_open_dnd = gst_scope_name_inp.clone();
        let proc_in_open_dnd2 = gst_scope_proc_inp.clone();
        let cls_in_open_dnd2 = gst_scope_cls_inp.clone();
        let name_in_open_dnd2 = gst_scope_name_inp.clone();
        let proc_in_open_app = gst_scope_proc_inp.clone();
        let cls_in_open_app = gst_scope_cls_inp.clone();
        let name_in_open_app = gst_scope_name_inp.clone();

        let target_sidebar_card = elevated_card(pal)
            .when(!is_narrow, |d| d.w(px(216.0)).flex_shrink_0())
            .when(is_narrow, |d| d.w_full())
            .p(px(10.0))
            .gap(px(10.0))
            // 分组 1：全局
            .child(
                v_flex()
                    .gap(px(3.0))
                    .child(
                        div()
                            .px(px(8.0))
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child("全局手势"),
                    )
                    .child(
                        nav_item(
                            "gst-nav-global".into(),
                            "globe",
                            pal.text_secondary,
                            "全局默认".to_string(),
                            None,
                            Some(global_cnt.to_string()),
                            selected_target == "global",
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_strings.insert("gst_selected_target".into(), "global".into());
                            this.gesture_active_profile_name = "default".into();
                            if this.gesture_editor_open {
                                this.close_gesture_editor(cx);
                            } else {
                                cx.notify();
                            }
                        })),
                    ),
            )
            .child(flat_divider(pal))
            // 分组 2：免打扰 / 禁用应用
            .child(
                v_flex()
                    .gap(px(3.0))
                    .child(
                        h_flex()
                            .px(px(8.0))
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child("免打扰 / 禁用"),
                            )
                            .child(
                                icon_button("gst-tree-add-dnd", "plus", "添加免打扰应用（禁用手势）", 22.0)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.gesture_add_scope_effect = 1;
                                        this.gesture_add_scope_open = true;
                                        this.ui_flags.insert("gst_scope_adv_open".into(), false);
                                        proc_in_open_dnd.update(cx, |s, cx| s.set_value("", window, cx));
                                        cls_in_open_dnd.update(cx, |s, cx| s.set_value("", window, cx));
                                        name_in_open_dnd.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .children(disabled_rules.iter().map(|(orig_i, r)| {
                        let rid = r.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let proc_n = r.get("processName").and_then(Value::as_str).unwrap_or("").to_string();
                        let rname = r
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(proc_n.as_str())
                            .to_string();
                        let tid = format!("rule:{rid}");
                        let active = selected_target == tid;
                        let tid_clk = tid.clone();
                        let rules_del = rules_all.clone();
                        let del_idx = *orig_i;

                        nav_item(
                            SharedString::from(format!("gst-nav-dnd-{orig_i}")),
                            "shield",
                            pal.danger,
                            rname,
                            if proc_n.is_empty() { None } else { Some(proc_n) },
                            None,
                            active,
                        )
                        .child(
                            div()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    icon_button(
                                        SharedString::from(format!("gst-nav-dnd-del-{orig_i}")),
                                        "x",
                                        "移除此免打扰规则",
                                        20.0,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = rules_del.clone();
                                        if del_idx < next.len() {
                                            next.remove(del_idx);
                                        }
                                        this.ui_strings.insert("gst_selected_target".into(), "global".into());
                                        this.gesture_active_profile_name = "default".into();
                                        this.invoke_host_action_and_refresh(
                                            "gesture.updateScopeRules",
                                            json!({ "rules": next }),
                                            "已移除该免打扰规则",
                                            "gesture",
                                            cx,
                                        );
                                    })),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_strings.insert("gst_selected_target".into(), tid_clk.clone());
                            if this.gesture_editor_open {
                                this.close_gesture_editor(cx);
                            } else {
                                cx.notify();
                            }
                        }))
                    }))
                    .when(disabled_rules.is_empty(), |col| {
                        col.child(
                            h_flex()
                                .id("gst-tree-empty-dnd-add")
                                .w_full()
                                .px(px(9.0))
                                .py(px(6.0))
                                .gap(px(6.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .items_center()
                                .border_1()
                                .border_color(pal.border_hairline)
                                .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.gesture_add_scope_effect = 1;
                                    this.gesture_add_scope_open = true;
                                    this.ui_flags.insert("gst_scope_adv_open".into(), false);
                                    proc_in_open_dnd2.update(cx, |s, cx| s.set_value("", window, cx));
                                    cls_in_open_dnd2.update(cx, |s, cx| s.set_value("", window, cx));
                                    name_in_open_dnd2.update(cx, |s, cx| s.set_value("", window, cx));
                                    this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                    cx.notify();
                                }))
                                .child(lucide_svg("plus", 12.5).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child("添加免打扰应用"),
                                ),
                        )
                    }),
            )
            .child(flat_divider(pal))
            // 分组 3：指定应用专属
            .child(
                v_flex()
                    .gap(px(3.0))
                    .child(
                        h_flex()
                            .px(px(8.0))
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child("指定应用专属"),
                            )
                            .child(
                                icon_button("gst-tree-add-app", "plus", "添加应用专属手势配置", 22.0)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.gesture_add_scope_effect = 2;
                                        this.gesture_add_scope_open = true;
                                        this.ui_flags.insert("gst_scope_adv_open".into(), false);
                                        proc_in_open_app.update(cx, |s, cx| s.set_value("", window, cx));
                                        cls_in_open_app.update(cx, |s, cx| s.set_value("", window, cx));
                                        name_in_open_app.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(has_browser_profile, |col| {
                        col.child(
                            nav_item(
                                "gst-nav-browser".into(),
                                "globe",
                                pal.text_secondary,
                                "浏览器通用".to_string(),
                                Some("Chrome / Edge / Firefox".to_string()),
                                Some(browser_cnt.to_string()),
                                selected_target == "profile:browser",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings
                                    .insert("gst_selected_target".into(), "profile:browser".into());
                                this.gesture_active_profile_name = "browser".into();
                                if this.gesture_editor_open {
                                    this.close_gesture_editor(cx);
                                } else {
                                    cx.notify();
                                }
                            })),
                        )
                    })
                    .children(custom_app_rules.iter().map(|(orig_i, r)| {
                        let rid = r.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let proc_n = r.get("processName").and_then(Value::as_str).unwrap_or("").to_string();
                        let prof_ref = r.get("profileName").and_then(Value::as_str).unwrap_or("").to_string();
                        let rname = r
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(proc_n.as_str())
                            .to_string();
                        let cnt = profile_count_of(&self.gesture_profiles, &prof_ref).unwrap_or(0);
                        let tid = format!("rule:{rid}");
                        let active = selected_target == tid;
                        let tid_clk = tid.clone();
                        let prof_clk = prof_ref.clone();
                        let rules_del = rules_all.clone();
                        let del_idx = *orig_i;

                        nav_item(
                            SharedString::from(format!("gst-nav-app-{orig_i}")),
                            gesture_target_icon(&proc_n),
                            pal.text_secondary,
                            rname,
                            if proc_n.is_empty() { None } else { Some(proc_n) },
                            Some(cnt.to_string()),
                            active,
                        )
                        .child(
                            div()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    icon_button(
                                        SharedString::from(format!("gst-nav-app-del-{orig_i}")),
                                        "x",
                                        "移除此应用规则",
                                        20.0,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = rules_del.clone();
                                        if del_idx < next.len() {
                                            next.remove(del_idx);
                                        }
                                        this.ui_strings.insert("gst_selected_target".into(), "global".into());
                                        this.gesture_active_profile_name = "default".into();
                                        this.invoke_host_action_and_refresh(
                                            "gesture.updateScopeRules",
                                            json!({ "rules": next }),
                                            "已移除该应用规则",
                                            "gesture",
                                            cx,
                                        );
                                    })),
                                ),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_strings.insert("gst_selected_target".into(), tid_clk.clone());
                            if !prof_clk.is_empty() {
                                this.gesture_active_profile_name = prof_clk.clone();
                            }
                            if this.gesture_editor_open {
                                this.close_gesture_editor(cx);
                            } else {
                                cx.notify();
                            }
                        }))
                    })),
            )
            .child(flat_divider(pal))
            // 分组 4：特殊系统区域
            .child(
                v_flex()
                    .gap(px(3.0))
                    .child(
                        div()
                            .px(px(8.0))
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child("特殊区域"),
                    )
                    .child(
                        nav_item(
                            "gst-nav-desktop".into(),
                            "monitor",
                            pal.text_secondary,
                            "Windows 桌面".to_string(),
                            None,
                            desktop_cnt.map(|n| n.to_string()),
                            selected_target == "special:desktop",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_strings
                                .insert("gst_selected_target".into(), "special:desktop".into());
                            this.gesture_active_profile_name = "special_desktop".into();
                            if desktop_cnt.is_none() {
                                this.invoke_host_action_and_refresh(
                                    "gesture.updateProfile",
                                    json!({
                                        "name": "special_desktop",
                                        "mappings": [],
                                        "triggerStates": {},
                                    }),
                                    "已初始化「Windows 桌面」专属手势配置",
                                    "gesture",
                                    cx,
                                );
                            } else if this.gesture_editor_open {
                                this.close_gesture_editor(cx);
                            } else {
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        nav_item(
                            "gst-nav-taskbar".into(),
                            "layout-grid",
                            pal.text_secondary,
                            "Windows 任务栏".to_string(),
                            None,
                            taskbar_cnt.map(|n| n.to_string()),
                            selected_target == "special:taskbar",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_strings
                                .insert("gst_selected_target".into(), "special:taskbar".into());
                            this.gesture_active_profile_name = "special_taskbar".into();
                            if taskbar_cnt.is_none() {
                                this.invoke_host_action_and_refresh(
                                    "gesture.updateProfile",
                                    json!({
                                        "name": "special_taskbar",
                                        "mappings": [],
                                        "triggerStates": {},
                                    }),
                                    "已初始化「Windows 任务栏」专属手势配置",
                                    "gesture",
                                    cx,
                                );
                            } else if this.gesture_editor_open {
                                this.close_gesture_editor(cx);
                            } else {
                                cx.notify();
                            }
                        })),
                    ),
            );

        // ── 构建右侧「添加应用目标」内联折叠卡（原生屏幕准星抓窗 + 常见软件预设 + 清晰运行中窗口卡片） ──
        let live_proc = gst_scope_proc_inp.read(cx).value().to_string();
        let live_cls = gst_scope_cls_inp.read(cx).value().to_string();
        let has_wildcard = live_proc.contains('*')
            || live_proc.contains('?')
            || live_cls.contains('*')
            || live_cls.contains('?');
        let scope_adv_open =
            *self.ui_flags.get("gst_scope_adv_open").unwrap_or(&false) || !live_cls.trim().is_empty();
        let is_screen_picking = self
            .ui_flags
            .get("screen_picking")
            .copied()
            .unwrap_or(false);
        let proc_in_save = gst_scope_proc_inp.clone();
        let cls_in_save = gst_scope_cls_inp.clone();
        let name_in_save = gst_scope_name_inp.clone();
        let proc_in_pick = gst_scope_proc_inp.clone();
        let cls_in_pick = gst_scope_cls_inp.clone();
        let name_in_pick = gst_scope_name_inp.clone();
        let rules_for_add = rules_all.clone();

        // ── 构建右侧详情主区 ──
        let prof_batch = active_profile_name.clone();
        let right_detail_col = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(12.0))
            // 添加应用规则折叠表单
            .when(self.gesture_add_scope_open, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(15.0))
                        .border_color(pal.accent_border)
                        .gap(px(11.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(if self.gesture_add_scope_effect == 1 {
                                                    "添加免打扰应用（前台自动禁用手势）"
                                                } else {
                                                    "添加指定应用专属手势配置"
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child("直接从屏幕点选任意窗口，或从运行中软件与常见软件预设中一键选取"),
                                        ),
                                )
                                .child(
                                    icon_button("gst-close-add-scope", "x", "收起", 24.0)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_native_screen_window_pick(cx);
                                            this.gesture_add_scope_open = false;
                                            cx.notify();
                                        })),
                                ),
                        )
                        // 第 1 层：原生屏幕准星抓窗（黄金主入口） + 22 款软件预设 + 刷新
                        .child(
                            h_flex()
                                .p(px(10.0))
                                .rounded(px(9.0))
                                .bg(if is_screen_picking { pal.accent_soft } else { pal.surface_bg })
                                .border_1()
                                .border_color(if is_screen_picking {
                                    pal.accent_border
                                } else {
                                    pal.border_hairline
                                })
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(if is_screen_picking {
                                            std_button("gst-cancel-screen-pick", "取消屏幕抓窗 (Esc)", BTN_H_STANDARD)
                                                .outline()
                                                .icon(t3k_btn_icon("x"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.cancel_native_screen_window_pick(cx);
                                                }))
                                        } else {
                                            std_button("gst-start-screen-pick", "从屏幕直接抓取窗口", BTN_H_STANDARD)
                                                .primary()
                                                .icon(t3k_btn_icon("crosshair"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.start_native_screen_window_pick("gesture_scope", cx);
                                                }))
                                        })
                                        .child(
                                            std_button("gst-open-presets-pick", "22 款常用软件预设", BTN_H_STANDARD)
                                                .outline()
                                                .icon(t3k_btn_icon("app-window"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_window_picker_modal(
                                                        "gesture_scope",
                                                        "从常用软件预设选择目标应用",
                                                        cx,
                                                    );
                                                    this.ui_strings.insert("wp_tab".into(), "presets".into());
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .child(
                                    std_button("gst-refresh-open-wins", "刷新窗口", BTN_H_COMPACT)
                                        .ghost()
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                            cx.notify();
                                        })),
                                ),
                        )
                        // 第 2 层：当前正在运行的软件（人类可读应用名 + 图标 + 淡色进程名，告别难懂裸 .exe 墙）
                        .when(!running_procs.is_empty(), |box_col| {
                            box_col.child(
                                v_flex()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child("或点击当前正在运行的软件快速填入："),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .children(running_procs.iter().take(10).enumerate().map(|(pi, (proc_n, wtitle))| {
                                                let pin = proc_in_pick.clone();
                                                let cin = cls_in_pick.clone();
                                                let nin = name_in_pick.clone();
                                                let p_val = proc_n.clone();
                                                let friendly = super::settings_modals::friendly_app_label_for_window(proc_n, wtitle);
                                                let t_val = friendly.clone();
                                                let selected = live_proc.trim().eq_ignore_ascii_case(proc_n);
                                                let tip = if wtitle.is_empty() {
                                                    format!("{friendly} ({proc_n})")
                                                } else {
                                                    format!("{wtitle}\n进程：{proc_n}")
                                                };
                                                h_flex()
                                                    .id(SharedString::from(format!("gst-sc-pick-{pi}")))
                                                    .px(px(9.0))
                                                    .py(px(5.0))
                                                    .gap(px(6.0))
                                                    .rounded(px(8.0))
                                                    .cursor_pointer()
                                                    .items_center()
                                                    .bg(if selected { pal.accent_soft } else { pal.surface_bg })
                                                    .border_1()
                                                    .border_color(if selected {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .hover(move |s| {
                                                        if selected {
                                                            s
                                                        } else {
                                                            s.bg(pal.wash).border_color(pal.accent_border)
                                                        }
                                                    })
                                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |_, _, window, cx| {
                                                        pin.update(cx, |s, cx| s.set_value(p_val.clone(), window, cx));
                                                        nin.update(cx, |s, cx| s.set_value(t_val.clone(), window, cx));
                                                        cin.update(cx, |s, cx| s.set_value("", window, cx));
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        lucide_svg(gesture_target_icon(proc_n), 13.0)
                                                            .text_color(if selected { pal.accent_text } else { pal.text_secondary }),
                                                    )
                                                    .child(
                                                        div()
                                                            .max_w(px(140.0))
                                                            .truncate()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if selected { pal.accent_text } else { pal.text_primary })
                                                            .child(friendly),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(proc_n.clone()),
                                                    )
                                            })),
                                    ),
                            )
                        })
                        // 第 3 层：精简双输入行（进程名 + 显示名称） + 折叠高级（窗口类名 / 通配符）
                        .child(
                            div()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row())
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child("目标进程名"),
                                        )
                                        .child(Input::new(&gst_scope_proc_inp).cleanable(true)),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child("显示名称"),
                                        )
                                        .child(Input::new(&gst_scope_name_inp).cleanable(true)),
                                ),
                        )
                        .when(scope_adv_open, |box_col| {
                            box_col.child(
                                v_flex()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child("高级：按窗口类名精准限定（支持 * / ? 通配符，留空匹配该软件所有窗口）"),
                                    )
                                    .child(Input::new(&gst_scope_cls_inp).cleanable(true)),
                            )
                        })
                        .when(has_wildcard, |box_col| {
                            box_col.child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(micro_tag("已识别通配符匹配", true, pal))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child("包含 * 或 ? 将自动启用通配符规则"),
                                    ),
                            )
                        })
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
                                        .flex_wrap()
                                        .child(
                                            segmented_track(pal).children(
                                                [(1i64, "禁用手势（免打扰）"), (2i64, "应用专属手势")]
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
                                            std_button(
                                                "gst-scope-toggle-adv",
                                                if scope_adv_open { "收起类名" } else { "高级：窗口类名" },
                                                BTN_H_COMPACT,
                                            )
                                            .ghost()
                                            .icon(t3k_btn_icon(if scope_adv_open {
                                                "chevron-up"
                                            } else {
                                                "sliders-horizontal"
                                            }))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let cur = *this
                                                    .ui_flags
                                                    .get("gst_scope_adv_open")
                                                    .unwrap_or(&false);
                                                this.ui_flags.insert("gst_scope_adv_open".into(), !cur);
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .child(
                                    std_button("gst-sc-save", "保存并切换", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let raw_proc = proc_in_save.read(cx).value().trim().to_string();
                                            let raw_cls = cls_in_save.read(cx).value().trim().to_string();
                                            let proc_norm = normalize_exe_name(&raw_proc);
                                            if proc_norm.is_empty() && raw_cls.is_empty() {
                                                this.toast_text = Some((
                                                    "请填写目标应用进程名（如 photoshop.exe）或窗口类名".into(),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let raw_name = name_in_save.read(cx).value().trim().to_string();
                                            let disp_name = if !raw_name.is_empty() {
                                                raw_name
                                            } else if !proc_norm.is_empty() {
                                                proc_norm.clone()
                                            } else {
                                                raw_cls.clone()
                                            };
                                            let match_mode = if proc_norm.contains('*')
                                                || proc_norm.contains('?')
                                                || raw_cls.contains('*')
                                                || raw_cls.contains('?')
                                            {
                                                1
                                            } else {
                                                0
                                            };
                                            let eff = if this.gesture_add_scope_effect == 2 { 2 } else { 1 };
                                            let key_seed = if !proc_norm.is_empty() {
                                                proc_norm.replace(['.', '*', '?'], "_")
                                            } else {
                                                raw_cls.replace(['.', '*', '?'], "_")
                                            };
                                            let prof_name = if eff == 2 {
                                                format!("app_{}", if !proc_norm.is_empty() { &proc_norm } else { &raw_cls })
                                            } else {
                                                String::new()
                                            };
                                            if eff == 2
                                                && !this.gesture_profiles.iter().any(|p| {
                                                    p.get("name").and_then(Value::as_str) == Some(prof_name.as_str())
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
                                                            "name": prof_name,
                                                            "mappings": base_maps,
                                                            "triggerStates": base_trigs,
                                                        }),
                                                    );
                                                }
                                            }
                                            let mut next_rules = rules_for_add.clone();
                                            let new_id = format!("scope_{}_{}", key_seed, next_rules.len() + 1);
                                            let new_rule = json!({
                                                "id": new_id,
                                                "name": disp_name,
                                                "enabled": true,
                                                "processName": proc_norm,
                                                "windowClass": raw_cls,
                                                "matchMode": match_mode,
                                                "effect": eff,
                                                "profileName": prof_name,
                                            });
                                            let target_rule_id = if !proc_norm.is_empty() {
                                                if let Some(pos) = next_rules.iter().position(|r| {
                                                    r.get("processName").and_then(Value::as_str).map(|x| x.eq_ignore_ascii_case(&proc_norm)).unwrap_or(false)
                                                        && r.get("windowClass").and_then(Value::as_str).unwrap_or("").eq_ignore_ascii_case(&raw_cls)
                                                }) {
                                                    let keep_id = next_rules[pos]
                                                        .get("id")
                                                        .and_then(Value::as_str)
                                                        .unwrap_or(&new_id)
                                                        .to_string();
                                                    let mut merged = new_rule;
                                                    if let Some(obj) = merged.as_object_mut() {
                                                        obj.insert("id".into(), json!(keep_id));
                                                    }
                                                    next_rules[pos] = merged;
                                                    keep_id
                                                } else {
                                                    next_rules.push(new_rule);
                                                    new_id
                                                }
                                            } else {
                                                next_rules.push(new_rule);
                                                new_id
                                            };

                                            this.ui_strings.insert(
                                                "gst_selected_target".into(),
                                                format!("rule:{target_rule_id}"),
                                            );
                                            if eff == 2 {
                                                this.gesture_active_profile_name = prof_name.clone();
                                            }
                                            this.gesture_add_scope_open = false;
                                            proc_in_save.update(cx, |s, cx| s.set_value("", window, cx));
                                            cls_in_save.update(cx, |s, cx| s.set_value("", window, cx));
                                            name_in_save.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.invoke_host_action_and_refresh(
                                                "gesture.updateScopeRules",
                                                json!({ "rules": next_rules }),
                                                if eff == 2 {
                                                    format!("已为 {disp_name} 创建专属手势配置")
                                                } else {
                                                    format!("已将 {disp_name} 加入手势免打扰")
                                                },
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // 目标头栏卡片（清晰显示“正在配置谁” + 策略切换或录制新手势入口）
            .child({
                let rule_opt_for_header = selected_rule_pair.clone();
                let rules_for_strat = rules_all.clone();
                elevated_card(pal)
                    .px(px(16.0))
                    .py(px(13.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(34.0))
                                            .flex_shrink_0()
                                            .rounded(px(9.0))
                                            .bg(if is_disabled_target {
                                                pal.control_track
                                            } else {
                                                pal.accent_soft
                                            })
                                            .border_1()
                                            .border_color(if is_disabled_target {
                                                pal.border_hairline
                                            } else {
                                                pal.accent_border
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                lucide_svg(target_icon, 16.0).text_color(
                                                    if is_disabled_target {
                                                        pal.danger
                                                    } else {
                                                        pal.accent_text
                                                    },
                                                ),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .truncate()
                                                    .child(target_title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .truncate()
                                                    .child(target_subtitle.clone()),
                                            ),
                                    ),
                            )
                            .child(if let Some((rule_idx, rule_val)) = rule_opt_for_header {
                                let cur_eff = rule_val.get("effect").and_then(Value::as_i64).unwrap_or(1);
                                let proc_s = rule_val.get("processName").and_then(Value::as_str).unwrap_or("").to_string();
                                let prof_s = rule_val.get("profileName").and_then(Value::as_str).unwrap_or("").to_string();
                                let rules_a = rules_for_strat.clone();
                                let rules_b = rules_for_strat.clone();
                                let proc_a = proc_s.clone();
                                let prof_a = prof_s.clone();

                                segmented_track(pal)
                                    .child(
                                        segmented_item("gst-tgt-custom", "自定义手势", cur_eff != 1, 24.0, pal)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if cur_eff != 1 {
                                                    return;
                                                }
                                                let next_prof = if !prof_a.is_empty() {
                                                    prof_a.clone()
                                                } else {
                                                    format!("app_{}", normalize_exe_name(&proc_a))
                                                };
                                                if !next_prof.is_empty()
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
                                                let mut next = rules_a.clone();
                                                if let Some(obj) = next.get_mut(rule_idx).and_then(Value::as_object_mut) {
                                                    obj.insert("effect".into(), json!(2));
                                                    obj.insert("profileName".into(), json!(next_prof));
                                                }
                                                this.gesture_active_profile_name = next_prof;
                                                this.invoke_host_action_and_refresh(
                                                    "gesture.updateScopeRules",
                                                    json!({ "rules": next }),
                                                    "已切换为应用专属手势模式",
                                                    "gesture",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        segmented_item("gst-tgt-dnd", "禁用免打扰", cur_eff == 1, 24.0, pal)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if cur_eff == 1 {
                                                    return;
                                                }
                                                let mut next = rules_b.clone();
                                                if let Some(obj) = next.get_mut(rule_idx).and_then(Value::as_object_mut) {
                                                    obj.insert("effect".into(), json!(1));
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "gesture.updateScopeRules",
                                                    json!({ "rules": next }),
                                                    "已将该应用设为手势免打扰",
                                                    "gesture",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .into_any_element()
                            } else {
                                std_button("gst-toggle-editor", "录制新手势", BTN_H_COMPACT)
                                    .primary()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_new_gesture_editor(window, cx);
                                    }))
                                    .into_any_element()
                            }),
                    )
            })
            // ── 分支 A：若当前目标处于免打扰禁用态，呈现简洁空态说明卡 ──
            .when(is_disabled_target, |col| {
                let rule_opt_restore = selected_rule_pair.clone();
                let rules_restore = rules_all.clone();
                col.child(
                    elevated_card(pal)
                        .p(px(28.0))
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .size(px(44.0))
                                .rounded(px(12.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide_svg("shield", 22.0).text_color(pal.danger)),
                        )
                        .child(
                            div()
                                .text_size(px(crate::typography::TYPE_SUBHEAD))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(format!("「{target_title}」已开启手势免打扰")),
                        )
                        .child(
                            div()
                                .max_w(px(440.0))
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .text_center()
                                .child("当该应用处于前台时，鼠标右键、中键、侧键与滚轮操作将 100% 原生放行，绝不拦截或触发手势。"),
                        )
                        .when_some(rule_opt_restore, |card, (ridx, rval)| {
                            let proc_s = rval.get("processName").and_then(Value::as_str).unwrap_or("").to_string();
                            let prof_s = rval.get("profileName").and_then(Value::as_str).unwrap_or("").to_string();
                            card.child(
                                div().pt(px(4.0)).child(
                                    std_button("gst-restore-custom", "切换为自定义手势", BTN_H_STANDARD)
                                        .outline()
                                        .icon(t3k_btn_icon("sliders-horizontal"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let next_prof = if !prof_s.is_empty() {
                                                prof_s.clone()
                                            } else {
                                                format!("app_{}", normalize_exe_name(&proc_s))
                                            };
                                            if !next_prof.is_empty()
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
                                            let mut next = rules_restore.clone();
                                            if let Some(obj) = next.get_mut(ridx).and_then(Value::as_object_mut) {
                                                obj.insert("effect".into(), json!(2));
                                                obj.insert("profileName".into(), json!(next_prof));
                                            }
                                            this.gesture_active_profile_name = next_prof;
                                            this.invoke_host_action_and_refresh(
                                                "gesture.updateScopeRules",
                                                json!({ "rules": next }),
                                                "已切换为应用专属手势模式",
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                ),
                            )
                        }),
                )
            })
            // ── 分支 B：正常手势配置态（紧凑触发药丸条 + 列对齐手势规则表） ──
            .when(!is_disabled_target, |col| {
                // 1. 紧凑「触发方式」图标药丸条（彻底告别 17 行竖墙与晦涩三态词）
                let trigger_strip_card = elevated_card(pal)
                    .px(px(15.0))
                    .py(px(12.0))
                    .gap(px(9.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("允许的触发方式"),
                                    )
                                    .child(micro_tag(
                                        format!("已开 {total_enabled_triggers} / 17"),
                                        total_enabled_triggers > 0,
                                        pal,
                                    ))
                                    .when(!edge_triggers_open && enabled_edge_triggers > 0, |r| {
                                        r.child(micro_tag(
                                            format!("含 {enabled_edge_triggers} 项屏幕边缘"),
                                            false,
                                            pal,
                                        ))
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(
                                        std_button(
                                            "gst-toggle-edge-trigs",
                                            if edge_triggers_open {
                                                "收起屏幕边缘 (12)"
                                            } else {
                                                "屏幕边缘触发 (12)"
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .icon(t3k_btn_icon(if edge_triggers_open {
                                            "chevron-up"
                                        } else {
                                            "chevron-down"
                                        }))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let next = !*this
                                                .ui_flags
                                                .get("gst_edge_triggers_open")
                                                .unwrap_or(&false);
                                            this.ui_flags.insert("gst_edge_triggers_open".into(), next);
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        icon_button(
                                            "gst-trig-reset",
                                            "rotate-ccw",
                                            "将当前目标的全部触发方式恢复默认",
                                            BTN_H_COMPACT,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "gesture.setTriggerBatch",
                                                json!({ "profile": prof_batch, "state": "default" }),
                                                "已将当前目标的触发方式恢复默认",
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    // 鼠标按键 5 枚主药丸（1 行直达，点一下即启/停）
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .items_center()
                            .children(GESTURE_MOUSE_TRIGGER_PILLS.iter().enumerate().map(|(pi, (tid, lbl))| {
                                let (on, _) = resolve_trigger_effective_enabled(
                                    active_profile.as_ref(),
                                    tid,
                                    &mappings,
                                );
                                let trig_id = *tid;
                                let trig_lbl = *lbl;
                                let prof_t = active_profile_name.clone();
                                h_flex()
                                    .id(SharedString::from(format!("gst-mpill-{pi}")))
                                    .px(px(10.0))
                                    .h(px(28.0))
                                    .rounded(px(99.0))
                                    .cursor_pointer()
                                    .gap(px(5.0))
                                    .items_center()
                                    .border_1()
                                    .when(on, |el| {
                                        el.bg(pal.accent_soft)
                                            .border_color(pal.accent_border)
                                    })
                                    .when(!on, |el| {
                                        el.bg(pal.surface_elevated)
                                            .border_color(pal.border_hairline)
                                            .hover(move |s| s.bg(pal.wash))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next_state = if on { "disabled" } else { "enabled" };
                                        if let Some(prof) = this.gesture_profiles.iter_mut().find(|p| {
                                            p.get("name").and_then(Value::as_str) == Some(prof_t.as_str())
                                        }) {
                                            write_dotted_value(
                                                prof,
                                                &format!("triggerStates.{trig_id}"),
                                                json!(next_state),
                                            );
                                        }
                                        this.invoke_host_action_and_refresh(
                                            "gesture.setTriggerState",
                                            json!({
                                                "profile": prof_t,
                                                "trigger": trig_id,
                                                "state": next_state,
                                            }),
                                            if on {
                                                format!("已关闭「{trig_lbl}」触发")
                                            } else {
                                                format!("已开启「{trig_lbl}」触发")
                                            },
                                            "gesture",
                                            cx,
                                        );
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg(if on { "check" } else { "mouse" }, 12.5)
                                            .text_color(if on { pal.accent_text } else { pal.text_muted }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if on { pal.accent_text } else { pal.text_secondary })
                                            .child(*lbl),
                                    )
                            })),
                    )
                    // 展开后的 3×4 屏幕边缘紧凑网格
                    .when(edge_triggers_open, |card| {
                        card.child(flat_divider(pal)).child(
                            v_flex().gap(px(7.0)).children(
                                GESTURE_EDGE_TRIGGER_GROUPS.iter().enumerate().map(|(gi, (gname, items))| {
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .w(px(60.0))
                                                .flex_shrink_0()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(*gname),
                                        )
                                        .children(items.iter().enumerate().map(|(ei, (tid, lbl))| {
                                            let (on, _) = resolve_trigger_effective_enabled(
                                                active_profile.as_ref(),
                                                tid,
                                                &mappings,
                                            );
                                            let trig_id = *tid;
                                            let trig_lbl = format!("{gname}·{lbl}");
                                            let prof_t = active_profile_name.clone();
                                            h_flex()
                                                .id(SharedString::from(format!("gst-epill-{gi}-{ei}")))
                                                .px(px(9.0))
                                                .h(px(26.0))
                                                .rounded(px(99.0))
                                                .cursor_pointer()
                                                .gap(px(4.5))
                                                .items_center()
                                                .border_1()
                                                .when(on, |el| {
                                                    el.bg(pal.accent_soft)
                                                        .border_color(pal.accent_border)
                                                })
                                                .when(!on, |el| {
                                                    el.bg(pal.surface_elevated)
                                                        .border_color(pal.border_hairline)
                                                        .hover(move |s| s.bg(pal.wash))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let next_state = if on { "disabled" } else { "enabled" };
                                                    if let Some(prof) = this.gesture_profiles.iter_mut().find(|p| {
                                                        p.get("name").and_then(Value::as_str) == Some(prof_t.as_str())
                                                    }) {
                                                        write_dotted_value(
                                                            prof,
                                                            &format!("triggerStates.{trig_id}"),
                                                            json!(next_state),
                                                        );
                                                    }
                                                    this.invoke_host_action_and_refresh(
                                                        "gesture.setTriggerState",
                                                        json!({
                                                            "profile": prof_t,
                                                            "trigger": trig_id,
                                                            "state": next_state,
                                                        }),
                                                        if on {
                                                            format!("已关闭「{trig_lbl}」")
                                                        } else {
                                                            format!("已开启「{trig_lbl}」")
                                                        },
                                                        "gesture",
                                                        cx,
                                                    );
                                                    cx.notify();
                                                }))
                                                .when(on, |r| {
                                                    r.child(lucide_svg("check", 11.5).text_color(pal.accent_text))
                                                })
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(if on { pal.accent_text } else { pal.text_secondary })
                                                        .child(*lbl),
                                                )
                                        }))
                                }),
                            ),
                        )
                    });

                // 2. 清晰列对齐的「手势规则表」卡片（双击即编辑、无 #编号、实体键帽、悬停排序）
                let rules_table_card = elevated_card(pal)
                    .p(px(15.0))
                    .gap(px(10.0))
                    // 工具栏：分类筛选 + 搜索框 + （应用规则模式下的录制按钮）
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
                                h_flex()
                                    .flex_1()
                                    .min_w(px(150.0))
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(Input::new(&gst_search_inp).cleanable(true)))
                                    .when(selected_rule_pair.is_some(), |r| {
                                        r.child(
                                            std_button("gst-toggle-editor-app", "录制新手势", BTN_H_COMPACT)
                                                .primary()
                                                .icon(t3k_btn_icon("plus"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_new_gesture_editor(window, cx);
                                                })),
                                        )
                                    }),
                            ),
                    )
                    // 宽屏列头锚点
                    .when(!is_narrow && !filtered_mappings.is_empty(), |card| {
                        card.child(
                            h_flex()
                                .w_full()
                                .px(px(6.0))
                                .pt(px(2.0))
                                .pb(px(4.0))
                                .border_b_1()
                                .border_color(pal.divider)
                                .gap(px(10.0))
                                .items_center()
                                .child(
                                    div()
                                        .w(px(142.0))
                                        .flex_shrink_0()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child("手势轨迹"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(format!("动作名称（{}/{}）", filtered_mappings.len(), total_mappings)),
                                )
                                .child(
                                    div()
                                        .w(px(196.0))
                                        .flex_shrink_0()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child("执行内容"),
                                )
                                .child(
                                    div()
                                        .w(px(46.0))
                                        .flex_shrink_0()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child("启用"),
                                )
                                .child(
                                    div()
                                        .w(px(94.0))
                                        .flex_shrink_0()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .text_right()
                                        .child("操作"),
                                ),
                        )
                    })
                    // 手势映射列表行
                    .child(if filtered_mappings.is_empty() {
                        div()
                            .py(px(20.0))
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .text_center()
                            .child(if total_mappings == 0 {
                                "当前目标暂无手势规则；点击「录制新手势」即可直接在屏幕上绘制添加"
                            } else {
                                "当前筛选条件下没有匹配的手势规则"
                            })
                            .into_any_element()
                    } else {
                        v_flex()
                            .children(filtered_mappings.into_iter().enumerate().map(|(row_idx, (orig_idx, m))| {
                                let code = m.get("gestureCode").and_then(Value::as_str).unwrap_or("").to_string();
                                let enabled = m.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                                let instant = m.get("instantExecute").and_then(Value::as_bool).unwrap_or(false);
                                let silent = m.get("silentToast").and_then(Value::as_bool).unwrap_or(false);
                                let action_val = m.get("action").cloned().unwrap_or_else(|| json!({}));
                                let atype = action_val.get("type").and_then(Value::as_i64).unwrap_or(-1);
                                let (aname, abdg, adet) = format_gesture_action_summary(&action_val, &self.domains);
                                let adesc = action_val
                                    .get("description")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let (pfx, pretty_track) = format_gesture_code_pretty(&code);
                                let track_badge = compact_gesture_badge(&pfx, &pretty_track);

                                let prof_sw = active_profile_name.clone();
                                let maps_sw = mappings.clone();
                                let trigs_sw = active_trigger_states.clone();
                                let code_sw = code.clone();
                                let prof_up = active_profile_name.clone();
                                let prof_dn = active_profile_name.clone();
                                let prof_del = active_profile_name.clone();
                                let maps_del = mappings.clone();
                                let trigs_del = active_trigger_states.clone();
                                let del_label = aname.clone();

                                let code_edit_btn = code.clone();
                                let action_edit_btn = action_val.clone();
                                let code_edit_dbl = code.clone();
                                let action_edit_dbl = action_val.clone();

                                let row_hover_key = format!("{active_profile_name}:{orig_idx}");
                                let is_row_hovered = self
                                    .ui_strings
                                    .get("_gst_hover_row")
                                    .map(|s| s == &row_hover_key)
                                    .unwrap_or(false);
                                let rhk_enter = row_hover_key.clone();

                                let show_detail_text = !adet.is_empty() && adet != aname;

                                div()
                                    .id(SharedString::from(format!("gst-rule-row-{orig_idx}")))
                                    .w_full()
                                    .px(px(6.0))
                                    .py(px(7.5))
                                    .rounded(px(R_CONTROL))
                                    .when(row_idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                        if *hovered {
                                            this.ui_strings.insert("_gst_hover_row".into(), rhk_enter.clone());
                                            cx.notify();
                                        } else if this.ui_strings.get("_gst_hover_row").map(String::as_str) == Some(rhk_enter.as_str()) {
                                            this.ui_strings.remove("_gst_hover_row");
                                            cx.notify();
                                        }
                                    }))
                                    // 支持直接双击整行打开编辑弹窗（对齐 WebView2 高效手感）
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, window, cx| {
                                            if ev.click_count >= 2 {
                                                this.open_edit_gesture_editor(
                                                    orig_idx,
                                                    code_edit_dbl.clone(),
                                                    action_edit_dbl.clone(),
                                                    instant,
                                                    silent,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }),
                                    )
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row().items_center())
                                    .gap(px(10.0))
                                    // 列 1：动态手势预览 + 紧贴的触发方式/方向短标签
                                    .child(
                                        h_flex()
                                            .when(!is_narrow, |d| d.w(px(142.0)).flex_shrink_0())
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(render_gesture_stroke_preview(
                                                SharedString::from(format!(
                                                    "gst-row-anim-{active_profile_name}-{orig_idx}-{code}"
                                                )),
                                                &code,
                                                GesturePreviewOptions {
                                                    width: 58.0,
                                                    height: 36.0,
                                                    animate: is_row_hovered,
                                                    dimmed: !enabled,
                                                    highlighted: is_row_hovered,
                                                    show_studio_grid: false,
                                                },
                                                pal,
                                            ))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if enabled { pal.text_secondary } else { pal.text_muted })
                                                    .child(track_badge),
                                            ),
                                    )
                                    // 列 2：动作名称 + 即时/静默徽章 + 简洁描述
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
                                                            .text_size(px(crate::typography::TYPE_BODY))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if enabled { pal.text_primary } else { pal.text_muted })
                                                            .child(aname),
                                                    )
                                                    .when(instant, |r| r.child(calm_dot_badge("即时", pal.warning, pal)))
                                                    .when(silent, |r| r.child(micro_tag("静默", false, pal))),
                                            )
                                            .when(!adesc.is_empty(), |col| {
                                                col.child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .child(adesc),
                                                )
                                            }),
                                    )
                                    // 列 3：执行内容（快捷键直接呈现实体键帽；内置命令等呈语义微点+干净自然语言）
                                    .child(
                                        h_flex()
                                            .when(!is_narrow, |d| d.w(px(196.0)).flex_shrink_0())
                                            .min_w_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(if atype == 0 && !adet.is_empty() && adet != "未配置按键" {
                                                kbd_combo_compact(&adet, pal).into_any_element()
                                            } else {
                                                h_flex()
                                                    .min_w_0()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(calm_dot_badge(
                                                        abdg,
                                                        match atype {
                                                            0 => pal.accent,
                                                            2 => pal.success,
                                                            3 => pal.warning,
                                                            _ => pal.text_muted,
                                                        },
                                                        pal,
                                                    ))
                                                    .when(show_detail_text, |r| {
                                                        r.child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(adet),
                                                        )
                                                    })
                                                    .into_any_element()
                                            }),
                                    )
                                    // 列 4：单条启用开关
                                    .child(
                                        div()
                                            .when(!is_narrow, |d| d.w(px(46.0)).flex_shrink_0())
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                            .child(
                                                Switch::new(SharedString::from(format!("gst-m-sw-{orig_idx}")))
                                                    .small()
                                                    .checked(enabled)
                                                    .on_change(cx.listener(move |this, next_en, _, cx| {
                                                        let mut next_maps = maps_sw.clone();
                                                        if let Some(obj) = next_maps.get_mut(orig_idx).and_then(Value::as_object_mut) {
                                                            obj.insert("enabled".into(), json!(*next_en));
                                                        }
                                                        let next_trigs = if *next_en {
                                                            ensure_trigger_enabled_for_code(&trigs_sw, &code_sw)
                                                        } else {
                                                            trigs_sw.clone()
                                                        };
                                                        this.invoke_host_action_and_refresh(
                                                            "gesture.updateProfile",
                                                            json!({
                                                                "name": prof_sw,
                                                                "mappings": next_maps,
                                                                "triggerStates": next_trigs,
                                                            }),
                                                            if *next_en { "已启用该手势规则" } else { "已停用该手势规则" },
                                                            "gesture",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    // 列 5：编辑/删除 + 悬停才显露的轻量化排序微图标（彻底去除常驻 ↑ ↓ 噪点）
                                    .child(
                                        h_flex()
                                            .when(!is_narrow, |d| d.w(px(94.0)).flex_shrink_0())
                                            .justify_end()
                                            .gap(px(2.0))
                                            .items_center()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                            .when(is_row_hovered && orig_idx > 0, |r| {
                                                r.child(
                                                    icon_button(
                                                        SharedString::from(format!("gst-m-up-{orig_idx}")),
                                                        "arrow-up",
                                                        "上移顺序",
                                                        24.0,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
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
                                                    })),
                                                )
                                            })
                                            .when(is_row_hovered && orig_idx + 1 < total_mappings, |r| {
                                                r.child(
                                                    icon_button(
                                                        SharedString::from(format!("gst-m-dn-{orig_idx}")),
                                                        "arrow-down",
                                                        "下移顺序",
                                                        24.0,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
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
                                                    })),
                                                )
                                            })
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("gst-m-ed-{orig_idx}")),
                                                    "pencil",
                                                    "编辑手势（也可直接双击行）",
                                                    24.0,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_edit_gesture_editor(
                                                        orig_idx,
                                                        code_edit_btn.clone(),
                                                        action_edit_btn.clone(),
                                                        instant,
                                                        silent,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                flat_trash_button(
                                                    SharedString::from(format!("gst-m-del-{orig_idx}")),
                                                    "删除此手势规则",
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next_maps = maps_del.clone();
                                                    if orig_idx < next_maps.len() {
                                                        next_maps.remove(orig_idx);
                                                    }
                                                    this.open_confirm_modal(
                                                        "确认删除手势规则",
                                                        format!("确定要从当前配置中移除手势「{del_label}」吗？此操作无法撤销。"),
                                                        "确认删除",
                                                        true,
                                                        "gesture.updateProfile",
                                                        json!({
                                                            "name": prof_del,
                                                            "mappings": next_maps,
                                                            "triggerStates": trigs_del,
                                                        }),
                                                        "已删除该手势规则",
                                                        "gesture",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    });

                col.child(trigger_strip_card).child(rules_table_card)
            });

        v_flex()
            .gap(px(12.0))
            // 仅在手动暂停手势时显示温和一键恢复横幅（常态零顶部大卡片噪音）
            .when(paused, |col| {
                col.child(
                    elevated_card(pal)
                        .px(px(14.0))
                        .py(px(10.0))
                        .border_color(pal.warning)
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
                                        .child(lucide_svg("pause", 15.0).text_color(pal.warning))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child("鼠标手势当前已临时暂停"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child("右键与侧键已恢复为系统原生拖拽"),
                                        ),
                                )
                                .child(
                                    std_button("gst-resume-paused", "立即恢复手势", BTN_H_COMPACT)
                                        .primary()
                                        .icon(t3k_btn_icon("play"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "gesture.togglePause",
                                                json!({}),
                                                "已恢复鼠标手势识别",
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            .when(!self.elevated, |col| {
                col.child(notice_banner(
                    "shield",
                    pal.warning,
                    "当前以标准用户权限运行",
                    "在任务管理器、管理员终端等高权限窗口上，Windows 会拦截非提权进程的鼠标手势；如需全局生效可在常规设置中开启管理员运行。",
                    pal,
                ))
            })
            // 左右 Master-Detail 工作台主体（窄屏自动上下堆叠）
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row().items_start())
                    .gap(px(14.0))
                    .child(target_sidebar_card)
                    .child(right_detail_col),
            )
            .into_any_element()
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 鼠标手势工作台 (gesture)
    //    - Tab `rules`:      经典左右 Master-Detail 作用目标树 + 紧凑触发药丸条 + 列对齐手势表
    //    - Tab `appearance`: 实时手势轨迹视觉预览画布 + 9 方向交互式教学指南
    //    - Tab `algorithm`:  VM/RDP 环境提醒 + 内置 33 款 CAD/3D 避让名单（与防误触兼容表单紧贴）
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_gesture_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        // ── Tab `appearance`: 专属实时轨迹视觉预览画布 + 9 方向交互式教学指南 ──
        if self.active_sub_tab == "appearance" {
            let gdom = self.domains.get("gesture");
            let trail_vis = gdom
                .and_then(|v| v.get("trailVisible"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let color_mode = gdom
                .and_then(|v| v.get("trailColorMode"))
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let raw_color = gdom
                .and_then(|v| v.get("trailColor"))
                .and_then(Value::as_str)
                .unwrap_or("#3B82F6");
            let trail_w = gdom
                .and_then(|v| v.get("trailWidth"))
                .and_then(Value::as_f64)
                .unwrap_or(2.5)
                .clamp(1.0, 12.0) as f32;
            let outline_w = gdom
                .and_then(|v| v.get("trailOutlineWidth"))
                .and_then(Value::as_f64)
                .unwrap_or(1.5)
                .clamp(0.0, 4.0) as f32;
            let show_hint = gdom
                .and_then(|v| v.get("showActionHint"))
                .and_then(Value::as_bool)
                .unwrap_or(true);

            let accent_spec = find_accent_spec(&self.accent);
            let custom_follows_theme = raw_color.trim().eq_ignore_ascii_case("auto");
            let custom_stroke_hex = if custom_follows_theme {
                pal.accent_hex
            } else {
                parse_hex_color(raw_color).unwrap_or(pal.accent_hex)
            };
            let stroke_col = calibrated_rgb(custom_stroke_hex);
            let stroke_glow = hex_alpha(custom_stroke_hex, 0x38);
            let stroke_h = (trail_w * 1.35).clamp(2.0, 14.0);

            let guide_items: &[(&str, &str, &str)] = &[
                ("U", "向上", "最大化 / 还原当前窗口"),
                ("D", "向下", "最小化当前窗口"),
                ("L", "向左", "浏览器后退 / 上一页"),
                ("R", "向右", "浏览器前进 / 下一页"),
                ("UL", "左上", "切换到左侧标签页"),
                ("UR", "右上", "新建标签页 / 打开搜索"),
                ("DL", "左下", "恢复刚关闭的标签页"),
                ("DR", "右下", "呼出区域截图或译图"),
                ("D-R", "下折右", "经典关闭当前标签页"),
            ];

            return v_flex()
                .gap(px(14.0))
                // 1. 实时轨迹预览舞台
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
                                                .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("实时手势轨迹视觉预览画布"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child("下方调整配色模式、线条粗细、外描边或动作提示开关时，预览舞台即时联动反馈"),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .child(micro_tag(
                                            if color_mode == "auto" {
                                                "自适应高对比".to_string()
                                            } else {
                                                format!("自定义 {raw_color}")
                                            },
                                            true,
                                            pal,
                                        ))
                                        .child(micro_tag(
                                            format!("线宽 {trail_w:.1}px · 描边 {outline_w:.1}px"),
                                            false,
                                            pal,
                                        )),
                                ),
                        )
                        // 深浅双背景对比画布
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row())
                                .gap(px(10.0))
                                .children([
                                    (false, "浅色窗口背景效果", 0xF4F4F6u32, 0x18181Bu32, 0xFFFFFFu32),
                                    (true, "深色窗口背景效果", 0x16171Bu32, 0xF4F4F6u32, 0x0B0C0Fu32),
                                ].into_iter().map(|(is_dark_bg, caption, bg_hex, fg_hex, outline_hex)| {
                                    let use_theme_adaptive =
                                        color_mode == "auto" || custom_follows_theme;
                                    let eff_hex = if use_theme_adaptive {
                                        if is_dark_bg {
                                            accent_spec.dark_text_hex
                                        } else {
                                            accent_spec.hex
                                        }
                                    } else {
                                        custom_stroke_hex
                                    };
                                    let eff_stroke = if use_theme_adaptive {
                                        calibrated_rgb(eff_hex)
                                    } else {
                                        stroke_col
                                    };
                                    let eff_glow = if use_theme_adaptive {
                                        hex_alpha(eff_hex, 0x38)
                                    } else {
                                        stroke_glow
                                    };
                                    let ring_col = gpui_kit::Hsla::from(rgb(outline_hex));

                                    div()
                                        .relative()
                                        .flex_1()
                                        .h(px(164.0))
                                        .rounded(px(R_CARD))
                                        .bg(rgb(bg_hex))
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .overflow_hidden()
                                        .p(px(12.0))
                                        // 角落标签
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(hex_alpha(fg_hex, 0x99))
                                                .child(caption),
                                        )
                                        // 模拟 L 形手势折线轨迹 (↓ →)
                                        .when(trail_vis, |stage| {
                                            let bar_pad = (outline_w * 0.9).max(0.0);
                                            stage
                                                // 起点光晕与圆点
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .left(px(58.0 - 5.0))
                                                        .top(px(36.0 - 5.0))
                                                        .size(px(10.0 + stroke_h * 0.6))
                                                        .rounded(px(99.0))
                                                        .bg(eff_glow),
                                                )
                                                // 竖向段 (↓)
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .left(px(58.0 - bar_pad))
                                                        .top(px(40.0 - bar_pad))
                                                        .w(px(stroke_h + bar_pad * 2.0))
                                                        .h(px(74.0 + bar_pad * 2.0))
                                                        .rounded(px(99.0))
                                                        .when(outline_w > 0.1, |el| el.bg(ring_col))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(
                                                            div()
                                                                .w(px(stroke_h))
                                                                .h(px(74.0))
                                                                .rounded(px(99.0))
                                                                .bg(eff_stroke),
                                                        ),
                                                )
                                                // 横向段 (→)
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .left(px(58.0 - bar_pad))
                                                        .top(px(114.0 - stroke_h - bar_pad))
                                                        .w(px(126.0 + bar_pad * 2.0))
                                                        .h(px(stroke_h + bar_pad * 2.0))
                                                        .rounded(px(99.0))
                                                        .when(outline_w > 0.1, |el| el.bg(ring_col))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(
                                                            div()
                                                                .w(px(126.0))
                                                                .h(px(stroke_h))
                                                                .rounded(px(99.0))
                                                                .bg(eff_stroke),
                                                        ),
                                                )
                                                // 终点方向光点
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .left(px(178.0))
                                                        .top(px(114.0 - stroke_h - 4.0))
                                                        .size(px(stroke_h + 8.0))
                                                        .rounded(px(99.0))
                                                        .bg(eff_glow)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(
                                                            div()
                                                                .size(px((stroke_h * 0.85).max(5.0)))
                                                                .rounded(px(99.0))
                                                                .bg(eff_stroke),
                                                        ),
                                                )
                                        })
                                        .when(!trail_vis, |stage| {
                                            stage.child(
                                                div()
                                                    .absolute()
                                                    .left(px(16.0))
                                                    .bottom(px(14.0))
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(hex_alpha(fg_hex, 0x88))
                                                    .child("轨迹绘制已隐藏（静默隐形手势模式）"),
                                            )
                                        })
                                        // 动作提示 HUD 胶囊
                                        .when(show_hint, |stage| {
                                            stage.child(
                                                h_flex()
                                                    .absolute()
                                                    .right(px(14.0))
                                                    .top(px(46.0))
                                                    .px(px(10.0))
                                                    .py(px(5.5))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(if is_dark_bg { rgb(0x26282F) } else { rgb(0x1E2026) })
                                                    .border_1()
                                                    .border_color(hsla(0.0, 0.0, 1.0, 0.14))
                                                    .shadow(floating_shadows(true))
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(eff_stroke)
                                                            .child("↓ →"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(0xF8FAFC))
                                                            .child("关闭当前标签页"),
                                                    ),
                                            )
                                        })
                                })),
                        ),
                )
                // 2. 9 方向手势交互式教学指南卡片
                .child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .child(
                            v_flex()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_SUBHEAD))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("9 方向基础手势与组合折线速查指南"),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child("按住触发键（默认右键）自然划出以下基础方向或折线组合，松开即毫秒触发；支持 8 方向与最多 8 段折线"),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .flex_wrap()
                                .children(guide_items.iter().enumerate().map(|(gi, (code_tok, title, hint))| {
                                    let hover_key = format!("guide:{gi}");
                                    let is_hovered = self
                                        .ui_strings
                                        .get("_gst_hover_guide")
                                        .map(|s| s == &hover_key)
                                        .unwrap_or(false);
                                    let hk_enter = hover_key.clone();
                                    h_flex()
                                        .id(SharedString::from(format!("gst-guide-card-{gi}")))
                                        .w(px(214.0))
                                        .p(px(10.0))
                                        .rounded(px(9.0))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(if is_hovered {
                                            pal.accent_border
                                        } else {
                                            pal.border_hairline
                                        })
                                        .gap(px(10.0))
                                        .items_center()
                                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                            if *hovered {
                                                this.ui_strings.insert("_gst_hover_guide".into(), hk_enter.clone());
                                                cx.notify();
                                            } else if this.ui_strings.get("_gst_hover_guide").map(String::as_str) == Some(hk_enter.as_str()) {
                                                this.ui_strings.remove("_gst_hover_guide");
                                                cx.notify();
                                            }
                                        }))
                                        .child(render_gesture_stroke_preview(
                                            SharedString::from(format!("gst-guide-anim-{gi}")),
                                            code_tok,
                                            GesturePreviewOptions {
                                                width: 58.0,
                                                height: 38.0,
                                                animate: is_hovered,
                                                dimmed: false,
                                                highlighted: is_hovered,
                                                show_studio_grid: false,
                                            },
                                            pal,
                                        ))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(*title),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .child(*hint),
                                                ),
                                        )
                                })),
                        ),
                )
                .into_any_element();
        }

        if self.active_sub_tab == "algorithm" {
            return self.render_gesture_algorithm_cards(pal, cx);
        }

        if self.active_sub_tab != "rules" && !self.active_sub_tab.is_empty() {
            return div().into_any_element();
        }

        self.render_gesture_rules_master_detail(pal, is_narrow, window, cx)
    }
    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 屏幕触发角工作台 (hotcorner)
    //    - 升级交互式显示器示意图（带精细屏幕边框 + 底座 + 四角激活点）
    //    - 内置动作升级为完整 51 项 BUILTIN_COMMANDS + 5 分类筛选 + 中英/拼音搜索
    //    - 自定义热键接入内联录键器 (begin_inline_hotkey_recording("hc-hotkey", true, cx))
    //    - 修复切换角落残留脏输入 Bug（非 hotkey 时强制清空输入框）
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_hotcorner_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let hc_param_inp = self.get_or_create_input(
            "hc-cmd-param",
            "目标分屏布局 ID 或工作区 ID（可在上方芯片一键点选）",
            window,
            cx,
        );

        let corner_val = |domains: &std::collections::HashMap<String, Value>, key: &str| -> String {
            let Some(c) = domains
                .get("hotcorner")
                .and_then(|v| v.pointer(&format!("/corners/{key}")))
            else {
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

        let corner_param = |domains: &std::collections::HashMap<String, Value>, key: &str| -> String {
            domains
                .get("hotcorner")
                .and_then(|v| v.pointer(&format!("/corners/{key}")))
                .and_then(|c| c.get("commandParam").or_else(|| c.get("builtinParam")))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        };

        let label_for = |domains: &std::collections::HashMap<String, Value>, raw: &str, param: &str| -> String {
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
            if let Ok(idx) = trimmed.parse::<i64>() {
                if (0..=MAX_BUILTIN_COMMAND_ID).contains(&idx) {
                    let base = builtin_command_label(idx);
                    let resolved = resolve_builtin_param_display(domains, idx, param);
                    return if resolved.is_empty() {
                        base.to_string()
                    } else {
                        format!("{base} · {resolved}")
                    };
                }
            }
            trimmed.to_string()
        };

        let active_cmd_cnt = Self::active_builtin_command_count();
        let hc_disabled = self
            .domains
            .get("hotcorner")
            .and_then(|d| d.get("enabled"))
            .and_then(Value::as_bool)
            == Some(false);

        let sel_corner = self.selected_hotcorner;
        let sel_title = match sel_corner {
            "topLeft" => "左上角",
            "topRight" => "右上角",
            "bottomLeft" => "左下角",
            _ => "右下角",
        };
        let sel_current = corner_val(&self.domains, sel_corner);
        let sel_param = corner_param(&self.domains, sel_corner);
        let sel_active_hotkey = sel_current.strip_prefix("hotkey:").map(String::from);
        let sel_builtin_idx = sel_current.parse::<i64>().unwrap_or(-1);
        let hk_recording_hc = self.inline_hotkey_target.as_deref() == Some("hc-hotkey");

        // 首次进入或后端刷新时按当前角同步 commandParam 输入框
        sync_input_from_backend(
            &mut self.text_input_last_backend,
            &format!("hc-cmd-param:{sel_corner}"),
            &sel_param,
            &hc_param_inp,
            window,
            cx,
        );

        let hc_param_for_pick = hc_param_inp.clone();
        let hc_param_for_save = hc_param_inp.clone();
        let hc_param_for_disable = hc_param_inp.clone();
        let hc_param_for_pill = hc_param_inp.clone();
        let hc_param_for_qhk = hc_param_inp.clone();
        let hc_param_for_ks = hc_param_inp.clone();

        // 预先构建内置功能选择器（透传专用参数输入框，支持分屏布局 / 工作区联动参数选择）
        let hc_builtin_picker = self.render_builtin_command_picker(
            "hc",
            sel_builtin_idx,
            Some(&hc_param_inp),
            None,
            None,
            None,
            Some(Box::new(move |this, cid, clbl, window, cx| {
                this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                    .update(cx, |s, cx| s.set_value("", window, cx));
                let cur_param = if cid == 39 || cid == 40 {
                    hc_param_for_pick.read(cx).value().trim().to_string()
                } else {
                    hc_param_for_pick.update(cx, |s, cx| s.set_value("", window, cx));
                    String::new()
                };
                let mut obj = json!({
                    "actionType": "builtin",
                    "commandIndex": cid as i64,
                    "keyStroke": "",
                });
                if !cur_param.is_empty() {
                    if let Some(m) = obj.as_object_mut() {
                        m.insert("commandParam".into(), json!(cur_param));
                    }
                }
                let dom = this
                    .domains
                    .entry("hotcorner".to_string())
                    .or_insert_with(|| json!({}));
                write_dotted_value(dom, &format!("corners.{sel_corner}"), obj.clone());
                let tip = if (cid == 39 || cid == 40) && cur_param.is_empty() {
                    format!("已选择「{clbl}」，请继续在下方点选或填写目标参数并保存")
                } else {
                    format!("已将{sel_title}动作设为：{clbl}")
                };
                this.invoke_host_action_and_refresh(
                    "hotcorner.updateSettings",
                    json!({ "corners": { sel_corner: obj } }),
                    tip,
                    "hotcorner",
                    cx,
                );
            })),
            pal,
            window,
            cx,
        );

        let domains_snap = self.domains.clone();
        let sel_current_lbl = label_for(&domains_snap, &sel_current, &sel_param);
        let render_corner_pill = |cid: &'static str, title: &'static str, cx: &mut Context<Self>| {
            let active = self.selected_hotcorner == cid;
            let raw_val = corner_val(&domains_snap, cid);
            let raw_param = corner_param(&domains_snap, cid);
            let cur_lbl = label_for(&domains_snap, &raw_val, &raw_param);
            let configured = !raw_val.is_empty();
            let ks_sync = raw_val.strip_prefix("hotkey:").unwrap_or("").to_string();
            let param_sync = raw_param.clone();
            let param_inp_click = hc_param_for_pill.clone();
            v_flex()
                .id(SharedString::from(format!("hc-stage-{cid}")))
                .flex_1()
                .px(px(10.0))
                .py(px(7.0))
                .min_w(px(92.0))
                .max_w(px(188.0))
                .rounded(px(R_CONTROL))
                .cursor_pointer()
                .bg(pal.surface_bg)
                .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                .when(!active, |el| {
                    el.border_1()
                        .border_color(pal.border_subtle)
                        .hover(move |s| s.border_color(pal.border_strong))
                })
                .gap(px(2.0))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.selected_hotcorner = cid;
                    // 切换角落时同步快捷键输入框与参数输入框，杜绝脏值残留
                    let next_ks = ks_sync.clone();
                    this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                        .update(cx, |s, cx| s.set_value(next_ks, window, cx));
                    let next_param = param_sync.clone();
                    param_inp_click.update(cx, |s, cx| s.set_value(next_param.clone(), window, cx));
                    this.text_input_last_backend
                        .insert(format!("hc-cmd-param:{cid}"), next_param);
                    cx.notify();
                }))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if active { pal.accent_text } else { pal.text_muted })
                                .child(title),
                        )
                        .child(
                            div()
                                .size(px(6.5))
                                .flex_shrink_0()
                                .rounded(px(99.0))
                                .bg(if active {
                                    pal.accent
                                } else if configured {
                                    pal.success
                                } else {
                                    pal.border_strong
                                }),
                        ),
                )
                .child(
                    truncated_text_with_tooltip(
                        SharedString::from(format!("hc-stage-lbl-{cid}")),
                        cur_lbl,
                        12.5,
                        FontWeight::SEMIBOLD,
                        if configured {
                            pal.text_primary
                        } else {
                            pal.text_muted
                        },
                    )
                    .w_full(),
                )
        };

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(14.0))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("桌面四角可视化配置"),
                    )
                    .child(
                        div()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(format!(
                                "点击下方显示器任意角落，从全部 {active_cmd_cnt} 项内置能力中挑选或录制自定义系统组合键"
                            )),
                    ),
            )
            // 总开关未开启时的清晰提示横幅
            .when(hc_disabled, |card| {
                card.child(notice_banner(
                    "info",
                    pal.warning,
                    "屏幕触发角总开关尚未开启",
                    "上方总开关尚未开启，开启后四角触发即刻生效；您仍可先提前配置好各个角落的动作。",
                    pal,
                ))
            })
            // 交互式真实物理比例阳极氧化铝合金显示器示意图（按主屏真实宽高比 1:1 缩放）
            .child({
                let (pw, ph) = crate::window_shell::primary_monitor_physical_resolution();
                let (mon_w, mon_h) = compute_monitor_mockup_size(
                    pw,
                    ph,
                    if is_narrow { 360.0 } else { 460.0 },
                    276.0,
                );
                let aspect = format_monitor_aspect_badge(pw, ph);
                let caption = Some(format!("主显示器比例 · {pw}×{ph} ({aspect})"));
                let screen_body = v_flex()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .p(px(12.0))
                    .justify_between()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(10.0))
                            .justify_between()
                            .child(render_corner_pill("topLeft", "左上角", cx))
                            .child(render_corner_pill("topRight", "右上角", cx)),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .justify_center()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                lucide_svg("monitor-up", 14.0)
                                    .flex_shrink_0()
                                    .text_color(pal.text_muted),
                            )
                            .child(
                                truncated_text_with_tooltip(
                                    "hc-stage-editing-label",
                                    format!("正在编辑：{sel_title} · {sel_current_lbl}"),
                                    11.8,
                                    FontWeight::MEDIUM,
                                    pal.text_muted,
                                )
                                .max_w(px((mon_w - 48.0).max(120.0))),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(10.0))
                            .justify_between()
                            .child(render_corner_pill("bottomLeft", "左下角", cx))
                            .child(render_corner_pill("bottomRight", "右下角", cx)),
                    );
                aluminum_monitor_mockup(mon_w, mon_h, caption, screen_body, pal)
                    .when(hc_disabled, |el| el.opacity(0.58))
            })
            .child(flat_divider(pal))
            // 选中角落的全量内置动作与自定义热键录键器
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(format!("配置 {sel_title} 触发动作")),
                                    )
                                    .child(micro_tag(
                                        format!("当前：{sel_current_lbl}"),
                                        !sel_current.is_empty(),
                                        pal,
                                    )),
                            )
                            .child(
                                std_button("hc-disable-corner", "禁用此角落（无动作）", BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("x"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        hc_param_for_disable
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        let obj = json!({
                                            "actionType": "none",
                                            "commandIndex": -1,
                                            "keyStroke": "",
                                            "commandParam": "",
                                        });
                                        let dom = this
                                            .domains
                                            .entry("hotcorner".to_string())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, &format!("corners.{sel_corner}"), obj.clone());
                                        this.invoke_host_action_and_refresh(
                                            "hotcorner.updateSettings",
                                            json!({ "corners": { sel_corner: obj } }),
                                            format!("已禁用{sel_title}触发动作"),
                                            "hotcorner",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    // 完整内置命令搜索与 5 分类筛选（支持布局 / 工作区联动）
                    .child(hc_builtin_picker)
                    // 当选中「应用指定分屏布局 / 启动指定工作区」时，提供专用目标参数输入框与一键保存按钮
                    .when(sel_builtin_idx == 39 || sel_builtin_idx == 40, |col| {
                        let target_kind = if sel_builtin_idx == 39 {
                            "目标分屏布局参数"
                        } else {
                            "目标工作区参数"
                        };
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(10.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(format!("{target_kind}（点选上方芯片后点击右侧保存生效）")),
                                )
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(Input::new(&hc_param_inp).cleanable(true)),
                                        )
                                        .child(
                                            std_button("hc-save-cmd-param", "保存目标参数", BTN_H_STANDARD)
                                                .flex_shrink_0()
                                                .primary()
                                                .icon(t3k_btn_icon("check"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let param_val = hc_param_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let obj = json!({
                                                        "actionType": "builtin",
                                                        "commandIndex": sel_builtin_idx,
                                                        "keyStroke": "",
                                                        "commandParam": param_val,
                                                    });
                                                    this.text_input_last_backend.insert(
                                                        format!("hc-cmd-param:{sel_corner}"),
                                                        param_val.clone(),
                                                    );
                                                    let dom = this
                                                        .domains
                                                        .entry("hotcorner".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        &format!("corners.{sel_corner}"),
                                                        obj.clone(),
                                                    );
                                                    let resolved = resolve_builtin_param_display(
                                                        &this.domains,
                                                        sel_builtin_idx,
                                                        &param_val,
                                                    );
                                                    let toast_msg = if resolved.is_empty() {
                                                        format!("已更新{sel_title}内置命令参数")
                                                    } else {
                                                        format!("已为{sel_title}绑定目标：{resolved}")
                                                    };
                                                    this.invoke_host_action_and_refresh(
                                                        "hotcorner.updateSettings",
                                                        json!({ "corners": { sel_corner: obj } }),
                                                        toast_msg,
                                                        "hotcorner",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    .child(flat_divider(pal))
                    // 自定义热键 + 录键器（实体键帽预设 + 单 Win 键或任意组合键）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child("高频系统组合键快捷绑定："),
                                    )
                                    .children(HOTCORNER_QUICK_HOTKEYS.iter().enumerate().map(|(qi, (ks, lbl))| {
                                        let active = sel_active_hotkey
                                            .as_deref()
                                            .map(|x| x.eq_ignore_ascii_case(ks))
                                            .unwrap_or(false);
                                        let ks_str = *ks;
                                        let lbl_str = *lbl;
                                        let p_clr = hc_param_for_qhk.clone();
                                        let hover_bg = pal.accent_soft;
                                        let hover_border = pal.accent;
                                        h_flex()
                                            .id(SharedString::from(format!("hc-qhk-{sel_corner}-{qi}")))
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .gap(px(6.0))
                                            .items_center()
                                            .rounded(px(8.0))
                                            .cursor_pointer()
                                            .bg(if active { pal.accent_soft } else { pal.surface_bg })
                                            .border_1()
                                            .border_color(if active { pal.accent } else { pal.border_subtle })
                                            .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                                                    .update(cx, |s, cx| s.set_value(ks_str, window, cx));
                                                p_clr.update(cx, |s, cx| s.set_value("", window, cx));
                                                let obj = json!({
                                                    "actionType": "hotkey",
                                                    "commandIndex": -1,
                                                    "keyStroke": ks_str,
                                                    "commandParam": "",
                                                });
                                                let dom = this
                                                    .domains
                                                    .entry("hotcorner".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, &format!("corners.{sel_corner}"), obj.clone());
                                                this.invoke_host_action_and_refresh(
                                                    "hotcorner.updateSettings",
                                                    json!({ "corners": { sel_corner: obj } }),
                                                    format!("已为{sel_title}绑定组合键 {ks_str}（{lbl_str}）"),
                                                    "hotcorner",
                                                    cx,
                                                );
                                            }))
                                            .child(kbd_combo_compact(ks_str, pal))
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
                                                        pal.text_secondary
                                                    })
                                                    .child(lbl_str),
                                            )
                                    })),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(200.0))
                                            .child(Input::new(self.lazy_input(super::LazyInputSlot::HotcornerKeystroke)).cleanable(true)),
                                    )
                                    .child(
                                        std_button(
                                            "hc-rec-hk",
                                            if hk_recording_hc { "请按键... (Esc取消)" } else { "录制按键" },
                                            BTN_H_STANDARD,
                                        )
                                        .flex_shrink_0()
                                        .when(hk_recording_hc, |b| b.primary())
                                        .when(!hk_recording_hc, |b| b.outline())
                                        .icon(t3k_btn_icon("keyboard"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.inline_hotkey_target.as_deref() == Some("hc-hotkey") {
                                                this.cancel_hotkey_recording(cx);
                                            } else {
                                                this.begin_inline_hotkey_recording("hc-hotkey", true, cx);
                                            }
                                        })),
                                    )
                                    .child(
                                        std_button("hc-apply-ks", "绑定自定义组合键", BTN_H_STANDARD)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let ks = this
                                                    .lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if ks.is_empty() {
                                                    this.toast_text = Some((
                                                        "请先录制或输入要绑定的自定义按键（支持单 Win 键或任意组合键）".into(),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                hc_param_for_ks
                                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                                let obj = json!({
                                                    "actionType": "hotkey",
                                                    "commandIndex": -1,
                                                    "keyStroke": ks,
                                                    "commandParam": "",
                                                });
                                                let dom = this
                                                    .domains
                                                    .entry("hotcorner".to_string())
                                                    .or_insert_with(|| json!({}));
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
    // 4. 窗口管理工作台 (window_manager) — 完整 4 页签零遗漏重铸
    //    - Hero: pinnedCount / trayMinimizedCount / !exeAvailable 告警 / 刷新状态
    //    - snap_zones: 多屏+虚桌绑定 / 过期审计清理 / 4入口按钮 / 布局CRUD / snapZones.excludedApps
    //    - workspaces: 搜索+排序 / 新建空白 / 红框捕获 / 单项启动+终端打开 / 内嵌全量编辑器 / 快捷方式 / 确认删除
    //    - quick_switch: 呼出 / 重置面板位置与尺寸 / 9 项切窗快捷键速查表
    //    - utilities: 4 快捷动作 / 2 边框实时预览 / altDrag.excludedApps / 完整窗口热键录制网格
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_window_manager_stage(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        // 预先初始化本页全部惰性输入控件（防止在 .when 闭包内借用冲突）
        let wm_new_lay_name_inp = self.get_or_create_input(
            "wm-new-layout-name",
            "新网格布局名称（如：双屏代码 2×2 / 三列文档）",
            window,
            cx,
        );
        let wm_rename_lay_inp = self.get_or_create_input(
            "wm-rename-layout-name",
            "输入新的布局名称...",
            window,
            cx,
        );
        let wm_snap_excl_inp = self.get_or_create_input(
            "wm-snap-excl-input",
            "输入 SnapZones 排除进程名（如 photoshop.exe）",
            window,
            cx,
        );
        let wm_altdrag_excl_inp = self.get_or_create_input(
            "wm-altdrag-excl-input",
            "输入 Alt 拖拽排除进程名（如 blender.exe / acad.exe）",
            window,
            cx,
        );
        let wm_ws_search_inp = self.get_or_create_input(
            "wm-ws-search-input",
            "搜索工作区名称、应用或文件夹路径...",
            window,
            cx,
        );
        let wm_ws_edit_name_inp = self.get_or_create_input(
            "wm-ws-edit-name",
            "工作区名称",
            window,
            cx,
        );
        if let Some(pending_ws_name) = self.ui_strings.remove("wm_ws_pending_edit_name") {
            wm_ws_edit_name_inp.update(cx, |s, cx| s.set_value(pending_ws_name, window, cx));
        }

        let wm_dom = self.domains.get("window_manager");
        let exe_available = wm_dom
            .and_then(|d| d.get("exeAvailable"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let raw_layouts: Vec<Value> = wm_dom
            .and_then(extract_snap_layouts_array)
            .cloned()
            .unwrap_or_default();
        let layouts: Vec<SnapLayoutModel> = if !raw_layouts.is_empty() {
            let parsed: Vec<SnapLayoutModel> = raw_layouts
                .iter()
                .map(|l| SnapLayoutModel {
                    id: l.get("id").and_then(Value::as_str).unwrap_or("").into(),
                    name: l.get("name").and_then(Value::as_str).unwrap_or("未命名布局").into(),
                    kind: l.get("type").and_then(Value::as_str).unwrap_or("grid").into(),
                    zones: resolve_snap_layout_zones(l),
                })
                .filter(|l| !l.zones.is_empty())
                .collect();
            if parsed.is_empty() {
                default_demo_snap_layouts()
            } else {
                parsed
            }
        } else {
            default_demo_snap_layouts()
        };

        let monitors = extract_wm_monitors(&self.ui_values);
        let vdesktops = extract_wm_vdesktops(&self.ui_values);
        let per_vd_enabled = wm_dom
            .and_then(|d| {
                d.pointer("/settings/snapZones/perVirtualDesktop")
                    .or_else(|| d.pointer("/snapZones/perVirtualDesktop"))
            })
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let monitor_bindings: serde_json::Map<String, Value> = wm_dom
            .and_then(|d| {
                d.pointer("/settings/snapZones/monitorBindings")
                    .or_else(|| d.pointer("/snapZones/monitorBindings"))
            })
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let sel_mon_id = self
            .ui_strings
            .get("wm_sel_mon")
            .cloned()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                monitors
                    .iter()
                    .find(|m| m.get("isPrimary").and_then(Value::as_bool).unwrap_or(false))
                    .or_else(|| monitors.first())
                    .and_then(|m| m.get("id").and_then(Value::as_str))
                    .map(String::from)
            })
            .unwrap_or_else(|| "primary".to_string());
        let sel_vd_id = self
            .ui_strings
            .get("wm_sel_vd")
            .cloned()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                vdesktops
                    .iter()
                    .find(|d| d.get("isCurrent").and_then(Value::as_bool).unwrap_or(false))
                    .or_else(|| vdesktops.first())
                    .and_then(|d| d.get("id").and_then(Value::as_str))
                    .map(String::from)
            })
            .unwrap_or_default();
        let binding_key = if per_vd_enabled && !sel_vd_id.is_empty() {
            format!("{sel_mon_id}@{sel_vd_id}")
        } else {
            sel_mon_id.clone()
        };
        let bound_layout_id = monitor_bindings
            .get(&binding_key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let effective_active_id = if !bound_layout_id.is_empty() {
            bound_layout_id.clone()
        } else {
            self.selected_snap_layout_id.clone()
        };
        let active_layout = layouts
            .iter()
            .find(|l| l.id == effective_active_id)
            .or_else(|| layouts.iter().find(|l| l.id == self.selected_snap_layout_id))
            .or_else(|| layouts.first())
            .cloned();
        let active_is_builtin = active_layout
            .as_ref()
            .and_then(|a| {
                raw_layouts
                    .iter()
                    .find(|r| r.get("id").and_then(Value::as_str) == Some(a.id.as_str()))
            })
            .and_then(|r| r.get("builtin").and_then(Value::as_bool))
            .unwrap_or_else(|| {
                active_layout
                    .as_ref()
                    .map(|a| a.id.starts_with("template_"))
                    .unwrap_or(true)
            });

        let audit_val = self.ui_values.get("wm_audit");
        let stale_mon_cnt = audit_val
            .and_then(|a| a.get("offlineMonitorCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let stale_vd_cnt = audit_val
            .and_then(|a| a.get("removedDesktopCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let stale_total = stale_mon_cnt + stale_vd_cnt;

        let snap_excluded_apps: Vec<String> = wm_dom
            .and_then(|d| {
                d.pointer("/settings/snapZones/excludedApps")
                    .or_else(|| d.pointer("/snapZones/excludedApps"))
            })
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();
        let altdrag_excluded_apps: Vec<String> = wm_dom
            .and_then(|d| {
                d.pointer("/settings/altDrag/excludedApps")
                    .or_else(|| d.pointer("/altDrag/excludedApps"))
            })
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();

        let saved_workspaces: Vec<Value> = wm_dom
            .and_then(|v| {
                v.pointer("/settings/workspaces/items")
                    .or_else(|| v.pointer("/settings/workspaces/list"))
            })
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        // 为正在编辑的工作区每个 app 提前创建 args 输入框
        let editing_ws_id = self.ui_strings.get("wm_ws_editing_id").cloned().unwrap_or_default();
        let editing_ws_app_args_inputs: Vec<gpui_kit::Entity<gpui_kit::component::input::InputState>> =
            if self.active_sub_tab == "workspaces" && !editing_ws_id.is_empty() {
                if let Some(ws) = saved_workspaces
                    .iter()
                    .find(|w| w.get("id").and_then(Value::as_str) == Some(editing_ws_id.as_str()))
                {
                    let apps = ws.get("apps").and_then(Value::as_array).cloned().unwrap_or_default();
                    let mut out = Vec::with_capacity(apps.len());
                    for (ai, app) in apps.iter().enumerate() {
                        let k = format!("wm-ws-app-args-{editing_ws_id}-{ai}");
                        let inp = self.get_or_create_input(&k, "启动参数（可选）", window, cx);
                        let backend_args = app.get("args").and_then(Value::as_str).unwrap_or("");
                        sync_input_from_backend(
                            &mut self.text_input_last_backend,
                            &k,
                            backend_args,
                            &inp,
                            window,
                            cx,
                        );
                        out.push(inp);
                    }
                    out
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

        let wm_dom_snap = self.domains.get("window_manager").cloned().unwrap_or_else(|| json!({}));
        let new_grid_open = *self.ui_flags.get("wm_new_grid_open").unwrap_or(&false);
        let new_grid_rows = self
            .ui_strings
            .get("wm_new_grid_rows")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(2)
            .clamp(1, 6);
        let new_grid_cols = self
            .ui_strings
            .get("wm_new_grid_cols")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(2)
            .clamp(1, 6);
        let rename_lay_open = *self.ui_flags.get("wm_rename_lay_open").unwrap_or(&false);
        let ws_sort_mode = self
            .ui_strings
            .get("wm_ws_sort")
            .cloned()
            .unwrap_or_else(|| "recent".to_string());
        let ws_search_q = wm_ws_search_inp.read(cx).value().trim().to_ascii_lowercase();

        // 后 3 个子页签委托至高内聚模块 `settings_pages_wm_tabs.rs`（1:1 对照经用户验证的 WebView2 架构）
        let custom_tab_el: Option<AnyElement> = match self.active_sub_tab.as_str() {
            "workspaces" => Some(self.render_wm_workspaces_tab(
                &wm_dom_snap,
                &saved_workspaces,
                &monitors,
                &layouts,
                active_layout.as_ref(),
                &editing_ws_id,
                &editing_ws_app_args_inputs,
                &wm_ws_search_inp,
                &wm_ws_edit_name_inp,
                &ws_sort_mode,
                &ws_search_q,
                exe_available,
                pal,
                is_narrow,
                window,
                cx,
            )),
            "quick_switch" => Some(self.render_wm_quick_switch_tab(
                &wm_dom_snap,
                exe_available,
                pal,
                is_narrow,
                window,
                cx,
            )),
            "utilities" => Some(self.render_wm_utilities_tab(
                &wm_dom_snap,
                &altdrag_excluded_apps,
                &wm_altdrag_excl_inp,
                exe_available,
                pal,
                is_narrow,
                window,
                cx,
            )),
            _ => None,
        };

        v_flex()
            .gap(px(14.0))
            // 0. !exeAvailable 引擎文件缺失告警（仅组件缺失时显示，自带重新检测动作；模块总开关统一归属「功能模块」）
            .when(!exe_available, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(14.0))
                        .border_color(pal.danger)
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(10.0))
                                        .items_start()
                                        .child(
                                            lucide_svg("circle-alert", 16.0)
                                                .flex_shrink_0()
                                                .mt(px(2.0))
                                                .text_color(pal.danger),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child("未检测到 WindowKit 引擎组件 (Tools3000_WindowKit.exe)"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .child("请检查安装目录是否完整或被安全软件隔离；修复文件后点击右侧「重新检测」即可恢复全部窗口管理能力。"),
                                                ),
                                        ),
                                )
                                .child(
                                    std_button("wm-recheck-exe", "重新检测", BTN_H_COMPACT)
                                        .outline()
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.fetch_domain_for_page("window_manager", cx);
                                            if is_ipc_connected() {
                                                let dirty = this.async_dirty.clone();
                                                call_rpc(
                                                    "settings",
                                                    "windowManager.getRuntimeStats",
                                                    json!({}),
                                                    move |v| {
                                                        push_control_async(
                                                            "wm_runtime_stats_full",
                                                            v,
                                                            &dirty,
                                                        );
                                                    },
                                                );
                                            }
                                            this.toast_text = Some((
                                                "已重新检测窗口管理组件与显示器拓扑".into(),
                                                false,
                                            ));
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
            // ── TAB 1: snap_zones ──────────────────────────────────────────────
            .when(self.active_sub_tab == "snap_zones" || self.active_sub_tab.is_empty(), |col| {
                // 按当前选中显示器的真实物理分辨率比例动态驱动虚拟显示器宽高（原生兼容 16:10 / 16:9 / 21:9 / 9:16 竖屏）
                let sel_mon_obj = monitors
                    .iter()
                    .find(|m| m.get("id").and_then(Value::as_str) == Some(sel_mon_id.as_str()))
                    .or_else(|| monitors.first());
                let (sel_mon_phys_w, sel_mon_phys_h) = sel_mon_obj
                    .and_then(|m| {
                        let w = m.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                        let h = m.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                        if w > 0 && h > 0 { Some((w, h)) } else { None }
                    })
                    .unwrap_or_else(crate::window_shell::primary_monitor_physical_resolution);
                let sel_mon_aspect = format_monitor_aspect_badge(sel_mon_phys_w, sel_mon_phys_h);
                let sel_mon_name = sel_mon_obj
                    .and_then(|m| m.get("name").and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("主显示器")
                    .to_string();
                let (stage_w, stage_h) = compute_monitor_mockup_size(
                    sel_mon_phys_w,
                    sel_mon_phys_h,
                    if is_narrow { 360.0 } else { 480.0 },
                    276.0,
                );
                let mon_for_edit = sel_mon_id.clone();
                let vd_for_edit = sel_vd_id.clone();
                let lay_for_edit = active_layout.as_ref().map(|l| l.id.clone()).unwrap_or_default();
                let bkey_reset = binding_key.clone();
                let bindings_reset = monitor_bindings.clone();
                let raw_lays_create = raw_layouts.clone();
                let raw_lays_rename = raw_layouts.clone();
                let raw_lays_dup = raw_layouts.clone();
                let raw_lays_del = raw_layouts.clone();
                let new_lay_inp_save = wm_new_lay_name_inp.clone();
                let rename_inp_save = wm_rename_lay_inp.clone();
                let rename_inp_open = wm_rename_lay_inp.clone();
                let active_lay_id_ops = active_layout.as_ref().map(|l| l.id.clone()).unwrap_or_default();
                let active_lay_name_ops = active_layout.as_ref().map(|l| l.name.clone()).unwrap_or_default();
                let active_lay_friendly = active_layout
                    .as_ref()
                    .map(|l| friendly_snap_layout_name(&l.name, l.zones.len()))
                    .unwrap_or_else(|| "主次三栏".to_string());
                let bound_lay_friendly = if bound_layout_id.is_empty() {
                    String::new()
                } else {
                    layouts
                        .iter()
                        .find(|l| l.id == bound_layout_id)
                        .map(|l| friendly_snap_layout_name(&l.name, l.zones.len()))
                        .unwrap_or_else(|| "自定义布局".to_string())
                };
                let scope_summary = friendly_wm_scope_summary(
                    &monitors,
                    &sel_mon_id,
                    &vdesktops,
                    &sel_vd_id,
                    per_vd_enabled,
                );
                let snap_trigger_mode = wm_dom_snap
                    .pointer("/settings/snapZones/triggerMode")
                    .or_else(|| wm_dom_snap.pointer("/snapZones/triggerMode"))
                    .and_then(Value::as_str)
                    .unwrap_or("shift");
                let snap_trigger_hint = match snap_trigger_mode {
                    "right_click" => "拖动窗口时轻点右键即可吸附热区，点击下方缩略卡片实时切换",
                    "edge" => "拖动窗口贴近屏幕边缘即可自动吸附热区，点击下方缩略卡片实时切换",
                    _ => "拖动窗口按住 Shift 即可吸附热区，点击下方缩略卡片实时切换",
                };
                let snap_excl_add = snap_excluded_apps.clone();
                let snap_excl_all = snap_excluded_apps.clone();
                let snap_excl_inp_save = wm_snap_excl_inp.clone();

                col
                    // 过期绑定审计清理横幅
                    .when(stale_total > 0, |c| {
                        c.child(
                            elevated_card(pal)
                                .p(px(14.0))
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(10.0))
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(
                                                    lucide_svg("circle-alert", 15.0)
                                                        .flex_shrink_0()
                                                        .text_color(pal.warning),
                                                )
                                                .child(
                                                    truncated_text_with_tooltip(
                                                        "wm-stale-bindings-msg",
                                                        format!(
                                                            "检测到 {stale_total} 条过期分屏绑定（离线显示器 {stale_mon_cnt} 条 / 已删除桌面 {stale_vd_cnt} 条）"
                                                        ),
                                                        12.4,
                                                        FontWeight::SEMIBOLD,
                                                        pal.text_primary,
                                                    )
                                                    .flex_1(),
                                                ),
                                        )
                                        .child(
                                            std_button("wm-clean-stale", "一键清理", BTN_H_COMPACT)
                                                .flex_shrink_0()
                                                .outline()
                                                .icon(t3k_btn_icon("trash-2"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if !is_ipc_connected() {
                                                        this.toast_text = Some(("独立预览模式无法执行清理".into(), true));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let dirty = this.async_dirty.clone();
                                                    call_rpc(
                                                        "settings",
                                                        "windowManager.cleanStaleBindings",
                                                        json!({ "cleanOfflineMonitors": true, "cleanRemovedDesktops": true }),
                                                        move |v| {
                                                            push_control_async("wm_clean_stale", v, &dirty);
                                                        },
                                                    );
                                                    this.notify_async_dirty();
                                                })),
                                        ),
                                ),
                        )
                    })
                    // 主视觉舞台：现代铝合金微晶屏幕 + 可视化布局画廊 + 渐进式披露多屏范围
                    .child(
                        elevated_card(pal)
                            .p(px(18.0))
                            .gap(px(14.0))
                            .overflow_hidden()
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.5))
                                            .child(
                                                h_flex()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child("磁吸分屏布局"),
                                                    )
                                                    .child(micro_tag(
                                                        active_lay_friendly.clone(),
                                                        true,
                                                        pal,
                                                    )),
                                            )
                                            .child(
                                                truncated_text_with_tooltip(
                                                    "wm-snap-trigger-hint",
                                                    snap_trigger_hint,
                                                    12.0,
                                                    FontWeight::MEDIUM,
                                                    pal.text_muted,
                                                )
                                                .w_full(),
                                            ),
                                    )
                                    // 精炼操作集群：1 主钮 + 1 次钮 + 2 图标快捷钮（告别 4 枚长文按钮墙）
                                    .child(
                                        h_flex()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                std_button("wm-open-direct-ed", "全屏可视化编辑", BTN_H_COMPACT)
                                                    .primary()
                                                    .icon(t3k_btn_icon("pencil"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "windowManager.execAction",
                                                            json!({
                                                                "action": "open_layout_editor_direct",
                                                                "directEditor": true,
                                                                "monitorId": mon_for_edit,
                                                                "desktopId": vd_for_edit,
                                                                "layoutId": lay_for_edit,
                                                            }),
                                                            "已拉起 1:1 全屏交互式分屏编辑器",
                                                            "window_manager",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                std_button("preview-snap-zones", "预览热区", BTN_H_COMPACT)
                                                    .outline()
                                                    .icon(t3k_btn_icon("eye"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "windowManager.execAction",
                                                            json!({ "action": canonical_wm_action("show_zones_preview") }),
                                                            "已在当前屏幕触发分屏热区叠层预览",
                                                            "window_manager",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                icon_button(
                                                    "wm-open-lay-center",
                                                    "layout-grid",
                                                    "打开桌面布局管理中心",
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "windowManager.execAction",
                                                        json!({ "action": canonical_wm_action("open_layout_editor") }),
                                                        "已打开桌面布局管理中心",
                                                        "window_manager",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    "wm-import-pt",
                                                    "download",
                                                    "从 PowerToys FancyZones 导入已有分屏布局",
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if !is_ipc_connected() {
                                                        this.toast_text = Some((
                                                            "请从主程序启动以导入 PowerToys 布局".into(),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let dirty = this.async_dirty.clone();
                                                    call_rpc(
                                                        "settings",
                                                        "windowManager.importPowerToysLayouts",
                                                        json!({}),
                                                        move |v| {
                                                            push_control_async("wm_import_pt", v, &dirty);
                                                        },
                                                    );
                                                    this.notify_async_dirty();
                                                })),
                                            ),
                                    ),
                            )
                            // 渐进式披露的生效范围轻条（彻底隐藏 DISPLAY#...#{GUID} 硬件串，零溢出）
                            .when(!monitors.is_empty() || !vdesktops.is_empty(), |card| {
                                card.child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .px(px(11.0))
                                        .py(px(8.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(8.0))
                                        // 1. 显示器选择行：常驻展示当前检测到的物理屏幕、真实分辨率与宽高比（多屏可一键切换）
                                        .when(!monitors.is_empty(), |box_c| {
                                            box_c.child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(6.0))
                                                    .flex_wrap()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child("显示器："),
                                                    )
                                                    .children(monitors.iter().enumerate().map(|(mi, m)| {
                                                        let mid = m.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                                        let mname = m.get("name").and_then(Value::as_str).unwrap_or("显示器");
                                                        let mw = m.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                                                        let mh = m.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                                                        let prim = m.get("isPrimary").and_then(Value::as_bool).unwrap_or(false);
                                                        let aspect = format_monitor_aspect_badge(mw, mh);
                                                        let lbl = if mw > 0 && mh > 0 {
                                                            format!(
                                                                "{}{} ({mw}×{mh} · {aspect})",
                                                                mname,
                                                                if prim { " · 主屏" } else { "" }
                                                            )
                                                        } else {
                                                            format!("{}{}", mname, if prim { " · 主屏" } else { "" })
                                                        };
                                                        let active = mid == sel_mon_id;
                                                        let mid_clk = mid.clone();
                                                        selectable_chip(
                                                            SharedString::from(format!("wm-mon-{mi}")),
                                                            lbl,
                                                            active,
                                                            pal,
                                                        )
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.ui_strings.insert("wm_sel_mon".into(), mid_clk.clone());
                                                            cx.notify();
                                                        }))
                                                    })),
                                            )
                                        })
                                        // 2. 虚拟桌面选择行：常驻呈现全部 Windows 虚拟桌面 + 一键「按桌面独立绑定」微开关
                                        .when(!vdesktops.is_empty(), |box_c| {
                                            box_c.child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .flex_wrap()
                                                    .gap(px(6.0))
                                                    .child(
                                                        h_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .gap(px(6.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child("虚拟桌面："),
                                                            )
                                                            .children(vdesktops.iter().enumerate().map(|(vi, vd)| {
                                                                let vid = vd.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                                                let vname = vd
                                                                    .get("name")
                                                                    .and_then(Value::as_str)
                                                                    .map(str::trim)
                                                                    .filter(|s| !s.is_empty())
                                                                    .map(String::from)
                                                                    .unwrap_or_else(|| format!("桌面 {}", vi + 1));
                                                                let is_cur = vd.get("isCurrent").and_then(Value::as_bool).unwrap_or(false);
                                                                let lbl = if is_cur {
                                                                    format!("{vname} (当前)")
                                                                } else {
                                                                    vname
                                                                };
                                                                let active = per_vd_enabled && vid == sel_vd_id;
                                                                let vid_clk = vid.clone();
                                                                let enable_vd_on_click = !per_vd_enabled;
                                                                selectable_chip(
                                                                    SharedString::from(format!("wm-vd-{vi}")),
                                                                    lbl,
                                                                    active,
                                                                    pal,
                                                                )
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_strings.insert("wm_sel_vd".into(), vid_clk.clone());
                                                                    if enable_vd_on_click {
                                                                        let dom = this
                                                                            .domains
                                                                            .entry("window_manager".into())
                                                                            .or_insert_with(|| json!({}));
                                                                        write_dotted_value(
                                                                            dom,
                                                                            "settings.snapZones.perVirtualDesktop",
                                                                            json!(true),
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "windowManager.updateSettings",
                                                                            json!({ "settings": { "snapZones": { "perVirtualDesktop": true } } }),
                                                                            "已开启按虚拟桌面独立绑定，可为每个桌面指定专属分屏布局",
                                                                            "window_manager",
                                                                            cx,
                                                                        );
                                                                    } else {
                                                                        cx.notify();
                                                                    }
                                                                }))
                                                            })),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .id("wm-toggle-per-vd-quick")
                                                            .flex_shrink_0()
                                                            .h(px(24.0))
                                                            .px(px(9.0))
                                                            .gap(px(5.0))
                                                            .items_center()
                                                            .rounded(px(99.0))
                                                            .cursor_pointer()
                                                            .bg(if per_vd_enabled {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.surface_bg
                                                            })
                                                            .border_1()
                                                            .border_color(if per_vd_enabled {
                                                                pal.accent_border
                                                            } else {
                                                                pal.border_subtle
                                                            })
                                                            .hover(move |s| s.border_color(pal.accent_border))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let next_val = !per_vd_enabled;
                                                                let dom = this
                                                                    .domains
                                                                    .entry("window_manager".into())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "settings.snapZones.perVirtualDesktop",
                                                                    json!(next_val),
                                                                );
                                                                this.invoke_host_action_and_refresh(
                                                                    "windowManager.updateSettings",
                                                                    json!({ "settings": { "snapZones": { "perVirtualDesktop": next_val } } }),
                                                                    if next_val {
                                                                        "已开启按虚拟桌面独立绑定布局"
                                                                    } else {
                                                                        "已切换为全部虚拟桌面共用当前显示器布局"
                                                                    },
                                                                    "window_manager",
                                                                    cx,
                                                                );
                                                            }))
                                                            .child(
                                                                lucide_svg(
                                                                    if per_vd_enabled { "check" } else { "layers" },
                                                                    12.0,
                                                                )
                                                                .flex_shrink_0()
                                                                .text_color(if per_vd_enabled {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_muted
                                                                }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(if per_vd_enabled {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_secondary
                                                                    })
                                                                    .child(if per_vd_enabled {
                                                                        "按虚拟桌面独立绑定：开"
                                                                    } else {
                                                                        "按虚拟桌面独立绑定"
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                        })
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    h_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("monitor", 13.5)
                                                                .flex_shrink_0()
                                                                .text_color(pal.text_muted),
                                                        )
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                "wm-scope-summary-text",
                                                                if bound_lay_friendly.is_empty() {
                                                                    format!("当前生效：{scope_summary} · 跟随全局默认布局")
                                                                } else {
                                                                    format!("当前生效：{scope_summary} · 已独立绑定「{bound_lay_friendly}」")
                                                                },
                                                                12.0,
                                                                FontWeight::MEDIUM,
                                                                pal.text_secondary,
                                                            )
                                                            .flex_1(),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .flex_shrink_0()
                                                        .gap(px(4.0))
                                                        .items_center()
                                                        .when(!bound_layout_id.is_empty(), |r| {
                                                            r.child(
                                                                std_button("wm-reset-binding", "恢复默认", BTN_H_COMPACT)
                                                                    .ghost()
                                                                    .icon(t3k_btn_icon("rotate-ccw"))
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        let mut next_map = bindings_reset.clone();
                                                                        next_map.remove(&bkey_reset);
                                                                        let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                                        write_dotted_value(
                                                                            dom,
                                                                            "settings.snapZones.monitorBindings",
                                                                            Value::Object(next_map.clone()),
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "windowManager.updateSettings",
                                                                            json!({ "settings": { "snapZones": { "monitorBindings": next_map } } }),
                                                                            "已恢复该屏幕跟随全局默认布局",
                                                                            "window_manager",
                                                                            cx,
                                                                        );
                                                                    })),
                                                            )
                                                        })
                                                        .child(
                                                            icon_button(
                                                                "wm-refresh-stats",
                                                                "refresh-cw",
                                                                "刷新显示器与虚拟桌面拓扑",
                                                                BTN_H_COMPACT,
                                                            )
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.fetch_domain_for_page("window_manager", cx);
                                                                if is_ipc_connected() {
                                                                    let dirty = this.async_dirty.clone();
                                                                    call_rpc(
                                                                        "settings",
                                                                        "windowManager.getRuntimeStats",
                                                                        json!({}),
                                                                        move |v| {
                                                                            push_control_async(
                                                                                "wm_runtime_stats_full",
                                                                                v,
                                                                                &dirty,
                                                                            );
                                                                        },
                                                                    );
                                                                }
                                                                this.toast_text = Some((
                                                                    "已刷新显示器与虚拟桌面拓扑".into(),
                                                                    false,
                                                                ));
                                                                cx.notify();
                                                            })),
                                                        ),
                                                ),
                                        ),
                                )
                            })
                            // 现代阳极氧化超窄边微晶显示器预览舞台（1:1 遵循当前选中显示器的真实物理宽高比）
                            .child({
                                let usable_h = (stage_h - 10.0).max(60.0);
                                let zones_canvas = div()
                                    .relative()
                                    .w_full()
                                    .h_full()
                                    .when_some(active_layout.clone(), |stage, lay| {
                                        stage.children(lay.zones.into_iter().map(|z| {
                                            let gap = 5.0f32;
                                            let x = z.x_pct * stage_w + gap;
                                            let y = z.y_pct * usable_h + gap;
                                            let w = (z.w_pct * stage_w - gap * 2.0).max(28.0);
                                            let h = (z.h_pct * usable_h - gap * 2.0).max(28.0);
                                            let pct_w = (z.w_pct * 100.0).round() as u32;
                                            let pct_h = (z.h_pct * 100.0).round() as u32;
                                            let show_dim = w >= 82.0 && h >= 58.0;
                                            let zone_bg = if pal.dark {
                                                hex_alpha(pal.accent_hex, 0x22)
                                            } else {
                                                hex_alpha(0xFFFFFF, 0xDE)
                                            };
                                            div()
                                                .absolute()
                                                .left(px(x))
                                                .top(px(y))
                                                .w(px(w))
                                                .h(px(h))
                                                .rounded(px(7.0))
                                                .bg(zone_bg)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .size(px(24.0))
                                                        .rounded(px(99.0))
                                                        .bg(pal.accent_soft)
                                                        .border_1()
                                                        .border_color(pal.accent_border)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(pal.accent_text)
                                                        .child(z.index.to_string()),
                                                )
                                                .when(show_dim, |z_el| {
                                                    z_el.child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(format!("{pct_w}% × {pct_h}%")),
                                                    )
                                                })
                                        }))
                                    });
                                aluminum_monitor_mockup(
                                    stage_w,
                                    stage_h,
                                    Some(format!(
                                        "{sel_mon_name} 实际比例 · {sel_mon_phys_w}×{sel_mon_phys_h} ({sel_mon_aspect})"
                                    )),
                                    zones_canvas,
                                    pal,
                                )
                            })
                            // 可视化迷你缩略图布局画廊（含末尾「新建网格」卡片，一眼即懂零学习成本）
                            .child({
                                let bkey_clk_base = binding_key.clone();
                                let binds_clk_base = monitor_bindings.clone();
                                let has_mon_or_vd = !monitors.is_empty() || per_vd_enabled;
                                h_flex()
                                    .w_full()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .children(layouts.clone().into_iter().map(|lay| {
                                        let active = active_layout.as_ref().map(|a| a.id == lay.id).unwrap_or(false);
                                        let lid = lay.id.clone();
                                        let friendly = friendly_snap_layout_name(&lay.name, lay.zones.len());
                                        let friendly_click = friendly.clone();
                                        let zone_cnt = lay.zones.len();
                                        let bkey_c = bkey_clk_base.clone();
                                        let binds_c = binds_clk_base.clone();
                                        let thumb = render_mini_snap_thumbnail(&lay, active, pal);
                                        v_flex()
                                            .id(SharedString::from(format!("snap-lay-{}", lay.id)))
                                            .w(px(110.0))
                                            .px(px(8.0))
                                            .py(px(8.0))
                                            .rounded(px(9.0))
                                            .items_center()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                            .border_1()
                                            .border_color(if active { pal.accent } else { pal.border_hairline })
                                            .when(!active, |el| el.hover(move |s| s.bg(pal.wash).border_color(pal.border_strong)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.selected_snap_layout_id = lid.clone();
                                                let mut snap_patch = json!({ "activeLayoutId": lid });
                                                let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "settings.snapZones.activeLayoutId", json!(lid));
                                                if has_mon_or_vd && !bkey_c.is_empty() {
                                                    let mut next_b = binds_c.clone();
                                                    next_b.insert(bkey_c.clone(), json!(lid));
                                                    write_dotted_value(
                                                        dom,
                                                        "settings.snapZones.monitorBindings",
                                                        Value::Object(next_b.clone()),
                                                    );
                                                    if let Some(m) = snap_patch.as_object_mut() {
                                                        m.insert("monitorBindings".into(), Value::Object(next_b));
                                                    }
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "windowManager.updateSettings",
                                                    json!({ "settings": { "snapZones": snap_patch } }),
                                                    format!("已切换分屏布局：{friendly_click}"),
                                                    "window_manager",
                                                    cx,
                                                );
                                                cx.notify();
                                            }))
                                            .child(thumb)
                                            .child(
                                                v_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .gap(px(1.5))
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!("snap-lay-name-{}", lay.id)),
                                                            friendly.clone(),
                                                            12.0,
                                                            if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM },
                                                            if active { pal.accent_text } else { pal.text_primary },
                                                        )
                                                        .w_full()
                                                        .text_center(),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(format!("{zone_cnt} 分区")),
                                                    ),
                                            )
                                    }))
                                    // 画廊末尾：新建自定义网格卡片
                                    .child(
                                        v_flex()
                                            .id("wm-toggle-new-grid")
                                            .w(px(110.0))
                                            .px(px(8.0))
                                            .py(px(8.0))
                                            .rounded(px(9.0))
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if new_grid_open { pal.accent_soft } else { gpui_kit::transparent_black() })
                                            .border_1()
                                            .border_color(if new_grid_open { pal.accent } else { pal.border_strong })
                                            .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ui_flags.insert("wm_new_grid_open".into(), !new_grid_open);
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .w(px(62.0))
                                                    .h(px(36.0))
                                                    .rounded(px(5.0))
                                                    .bg(pal.control_track)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(
                                                        lucide_svg(if new_grid_open { "x" } else { "plus" }, 16.0)
                                                            .text_color(if new_grid_open { pal.accent_text } else { pal.text_secondary }),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .items_center()
                                                    .gap(px(1.5))
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if new_grid_open { pal.accent_text } else { pal.text_secondary })
                                                            .child(if new_grid_open { "收起创建" } else { "新建网格" }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child("自定义行列"),
                                                    ),
                                            ),
                                    )
                            })
                            // 轻量次操作行：重命名 / 复制 / 删除（已清除双加号，无冗余视觉噪音）
                            .child(flat_divider(pal))
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .items_center()
                                            .child(
                                                std_button("wm-lay-rename-btn", "重命名", BTN_H_COMPACT)
                                                    .ghost()
                                                    .icon(t3k_btn_icon("pencil"))
                                                    .on_click(cx.listener({
                                                        let cur_n = active_lay_name_ops.clone();
                                                        move |this, _, window, cx| {
                                                            let next_open = !rename_lay_open;
                                                            this.ui_flags.insert("wm_rename_lay_open".into(), next_open);
                                                            if next_open {
                                                                rename_inp_open.update(cx, |s, cx| s.set_value(cur_n.clone(), window, cx));
                                                            }
                                                            cx.notify();
                                                        }
                                                    })),
                                            )
                                            .child(
                                                std_button("wm-lay-dup-btn", "复制副本", BTN_H_COMPACT)
                                                    .ghost()
                                                    .icon(t3k_btn_icon("copy"))
                                                    .on_click(cx.listener({
                                                        let aid = active_lay_id_ops.clone();
                                                        let aname = active_lay_name_ops.clone();
                                                        move |this, _, _, cx| {
                                                            let mut next_lays = raw_lays_dup.clone();
                                                            let unix_ms = std::time::SystemTime::now()
                                                                .duration_since(std::time::UNIX_EPOCH)
                                                                .map(|d| d.as_millis())
                                                                .unwrap_or(0);
                                                            let new_id = format!("custom_grid_{unix_ms}");
                                                            let new_name = format!("{aname} (副本)");
                                                            let mut cloned = next_lays
                                                                .iter()
                                                                .find(|l| l.get("id").and_then(Value::as_str) == Some(aid.as_str()))
                                                                .cloned()
                                                                .unwrap_or_else(|| build_grid_layout_json(new_id.clone(), new_name.clone(), 2, 2));
                                                            if let Some(obj) = cloned.as_object_mut() {
                                                                obj.insert("id".into(), json!(new_id));
                                                                obj.insert("name".into(), json!(new_name));
                                                                obj.insert("builtin".into(), json!(false));
                                                            }
                                                            next_lays.push(cloned);
                                                            this.selected_snap_layout_id = new_id.clone();
                                                            let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "settings.snapZones.layouts", json!(next_lays));
                                                            this.invoke_host_action_and_refresh(
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "snapZones": { "layouts": next_lays, "activeLayoutId": new_id } } }),
                                                                format!("已复制并创建新布局「{new_name}」"),
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        }
                                                    })),
                                            )
                                            .when(!active_is_builtin && !active_lay_id_ops.is_empty(), |r| {
                                                let aid = active_lay_id_ops.clone();
                                                let aname = active_lay_name_ops.clone();
                                                r.child(
                                                    std_button("wm-lay-del-btn", "删除布局", BTN_H_COMPACT)
                                                        .ghost()
                                                        .icon(t3k_btn_icon("trash-2"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let mut next_lays = raw_lays_del.clone();
                                                            next_lays.retain(|l| l.get("id").and_then(Value::as_str) != Some(aid.as_str()));
                                                            let fallback_id = next_lays
                                                                .first()
                                                                .and_then(|l| l.get("id").and_then(Value::as_str))
                                                                .unwrap_or("template_priority_grid")
                                                                .to_string();
                                                            this.open_confirm_modal(
                                                                "删除自定义分屏布局",
                                                                format!("确定要删除分屏布局「{aname}」吗？删除后绑定此布局的屏幕将回退默认布局。"),
                                                                "确认删除",
                                                                true,
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "snapZones": { "layouts": next_lays, "activeLayoutId": fallback_id } } }),
                                                                format!("已删除分屏布局「{aname}」"),
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(format!("共 {} 套分屏模板", layouts.len())),
                                    ),
                            )
                            // 重命名内联行
                            .when(rename_lay_open, |card| {
                                let aid = active_lay_id_ops.clone();
                                card.child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(div().flex_1().min_w_0().child(Input::new(&wm_rename_lay_inp).cleanable(true)))
                                        .child(
                                            std_button("wm-lay-rename-ok", "保存名称", BTN_H_STANDARD)
                                                .flex_shrink_0()
                                                .primary()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let new_n = rename_inp_save.read(cx).value().trim().to_string();
                                                    if new_n.is_empty() {
                                                        this.toast_text = Some(("布局名称不能为空".into(), true));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let mut next_lays = raw_lays_rename.clone();
                                                    if let Some(obj) = next_lays
                                                        .iter_mut()
                                                        .find(|l| l.get("id").and_then(Value::as_str) == Some(aid.as_str()))
                                                        .and_then(Value::as_object_mut)
                                                    {
                                                        obj.insert("name".into(), json!(new_n));
                                                    }
                                                    this.ui_flags.insert("wm_rename_lay_open".into(), false);
                                                    let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "settings.snapZones.layouts", json!(next_lays));
                                                    this.invoke_host_action_and_refresh(
                                                        "windowManager.updateSettings",
                                                        json!({ "settings": { "snapZones": { "layouts": next_lays } } }),
                                                        format!("已重命名布局为「{new_n}」"),
                                                        "window_manager",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                )
                            })
                            // 新建网格布局面板（4 套快捷网格模板 + 行列 1..6 调整）
                            .when(new_grid_open, |card| {
                                let grid_tpls: &[(&str, usize, usize)] = &[
                                    ("左右双分 (1x2)", 1, 2),
                                    ("等宽三列 (1x3)", 1, 3),
                                    ("四宫格 (2x2)", 2, 2),
                                    ("六宫格 (2x3)", 2, 3),
                                ];
                                card.child(
                                    v_flex()
                                        .p(px(12.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(10.0))
                                        .child(
                                            h_flex()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(div().text_size(px(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child("快捷网格模板："))
                                                .children(grid_tpls.iter().enumerate().map(|(ti, (tlbl, tr, tc))| {
                                                    let r_v = *tr;
                                                    let c_v = *tc;
                                                    selectable_chip(
                                                        SharedString::from(format!("wm-ng-tpl-{ti}")),
                                                        *tlbl,
                                                        new_grid_rows == r_v && new_grid_cols == c_v,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.ui_strings.insert("wm_new_grid_rows".into(), r_v.to_string());
                                                        this.ui_strings.insert("wm_new_grid_cols".into(), c_v.to_string());
                                                        cx.notify();
                                                    }))
                                                })),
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
                                                        .child(div().text_size(px(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).child("行数 (1-6)："))
                                                        .child(
                                                            std_button("wm-ng-r-dec", "-", BTN_H_COMPACT)
                                                                .outline()
                                                                .disabled(new_grid_rows <= 1)
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_strings.insert(
                                                                        "wm_new_grid_rows".into(),
                                                                        new_grid_rows.saturating_sub(1).max(1).to_string(),
                                                                    );
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(micro_tag(format!("{new_grid_rows} 行"), true, pal))
                                                        .child(
                                                            std_button("wm-ng-r-inc", "+", BTN_H_COMPACT)
                                                                .outline()
                                                                .disabled(new_grid_rows >= 6)
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_strings.insert(
                                                                        "wm_new_grid_rows".into(),
                                                                        (new_grid_rows + 1).min(6).to_string(),
                                                                    );
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(div().text_size(px(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).child("列数 (1-6)："))
                                                        .child(
                                                            std_button("wm-ng-c-dec", "-", BTN_H_COMPACT)
                                                                .outline()
                                                                .disabled(new_grid_cols <= 1)
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_strings.insert(
                                                                        "wm_new_grid_cols".into(),
                                                                        new_grid_cols.saturating_sub(1).max(1).to_string(),
                                                                    );
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(micro_tag(format!("{new_grid_cols} 列"), true, pal))
                                                        .child(
                                                            std_button("wm-ng-c-inc", "+", BTN_H_COMPACT)
                                                                .outline()
                                                                .disabled(new_grid_cols >= 6)
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_strings.insert(
                                                                        "wm_new_grid_cols".into(),
                                                                        (new_grid_cols + 1).min(6).to_string(),
                                                                    );
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                )
                                                .child(micro_tag(format!("共 {} 区", new_grid_rows * new_grid_cols), false, pal)),
                                        )
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .child(div().flex_1().min_w_0().child(Input::new(&wm_new_lay_name_inp).cleanable(true)))
                                                .child(
                                                    std_button("wm-ng-save", "创建并启用布局", BTN_H_STANDARD)
                                                        .flex_shrink_0()
                                                        .primary()
                                                        .icon(t3k_btn_icon("check"))
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            let raw_n = new_lay_inp_save.read(cx).value().trim().to_string();
                                                            let final_n = if raw_n.is_empty() {
                                                                format!("自定义网格 {new_grid_rows}x{new_grid_cols}")
                                                            } else {
                                                                raw_n
                                                            };
                                                            let unix_ms = std::time::SystemTime::now()
                                                                .duration_since(std::time::UNIX_EPOCH)
                                                                .map(|d| d.as_millis())
                                                                .unwrap_or(0);
                                                            let new_id = format!("custom_grid_{unix_ms}");
                                                            let new_lay = build_grid_layout_json(
                                                                new_id.clone(),
                                                                final_n.clone(),
                                                                new_grid_rows,
                                                                new_grid_cols,
                                                            );
                                                            let mut next_lays = raw_lays_create.clone();
                                                            next_lays.push(new_lay);
                                                            this.selected_snap_layout_id = new_id.clone();
                                                            this.ui_flags.insert("wm_new_grid_open".into(), false);
                                                            new_lay_inp_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                            let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "settings.snapZones.layouts", json!(next_lays));
                                                            write_dotted_value(dom, "settings.snapZones.activeLayoutId", json!(new_id));
                                                            this.invoke_host_action_and_refresh(
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "snapZones": { "layouts": next_lays, "activeLayoutId": new_id } } }),
                                                                format!("已创建并启用网格布局「{final_n}」"),
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        ),
                                )
                            }),
                    )
                    // snapZones.excludedApps 应用排除名单卡片
                    .child(
                        elevated_card(pal)
                            .p(px(16.0))
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(format!("SnapZones 排除应用名单 ({})", snap_excluded_apps.len())),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child("拖动名单中软件的窗口时绝不弹出磁吸分屏热区"),
                                            ),
                                    )
                                    .child(
                                        std_button("wm-snap-excl-pick", "从屏幕抓取 / 选择应用", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("crosshair"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_window_picker_modal(
                                                    "wm_snap_excl",
                                                    "选择 SnapZones 排除应用",
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .child(div().flex_1().min_w_0().child(Input::new(&wm_snap_excl_inp).cleanable(true)))
                                    .child(
                                        std_button("wm-snap-excl-add", "添加排除", BTN_H_STANDARD)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("plus"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let norm = normalize_exe_name(&snap_excl_inp_save.read(cx).value());
                                                if norm.is_empty() {
                                                    this.toast_text = Some(("请输入要排除的进程名（如 photoshop.exe）".into(), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                let mut next = snap_excl_add.clone();
                                                if !next.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                                                    next.push(norm);
                                                }
                                                snap_excl_inp_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "settings.snapZones.excludedApps", json!(next));
                                                this.invoke_host_action_and_refresh(
                                                    "windowManager.updateSettings",
                                                    json!({ "settings": { "snapZones": { "excludedApps": next } } }),
                                                    "已更新 SnapZones 排除应用名单",
                                                    "window_manager",
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .when(!snap_excluded_apps.is_empty(), |card| {
                                card.child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .child(flat_divider(pal))
                                        .children(snap_excluded_apps.into_iter().enumerate().map(|(i, app)| {
                                            let app_rm = app.clone();
                                            let list_now = snap_excl_all.clone();
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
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
                                                        .child(
                                                            lucide_svg("shield", 13.5)
                                                                .flex_shrink_0()
                                                                .text_color(pal.text_muted),
                                                        )
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                SharedString::from(format!("wm-snap-excl-app-{i}")),
                                                                app,
                                                                12.4,
                                                                FontWeight::MEDIUM,
                                                                pal.text_primary,
                                                            )
                                                            .flex_1(),
                                                        ),
                                                )
                                                .child(
                                                    flat_trash_button(
                                                        SharedString::from(format!("wm-snap-excl-del-{i}")),
                                                        "移除排除应用",
                                                        pal,
                                                    )
                                                    .flex_shrink_0()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = list_now.clone();
                                                        next.retain(|x| !x.eq_ignore_ascii_case(&app_rm));
                                                        let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "settings.snapZones.excludedApps", json!(next));
                                                        this.invoke_host_action_and_refresh(
                                                            "windowManager.updateSettings",
                                                            json!({ "settings": { "snapZones": { "excludedApps": next } } }),
                                                            "已从 SnapZones 排除名单移除该应用",
                                                            "window_manager",
                                                            cx,
                                                        );
                                                    })),
                                                )
                                        })),
                                )
                            }),
                    )
            })
            // ── TAB 2/3/4: 委托至 settings_pages_wm_tabs.rs（WebView2 经验证架构） ──
            .when_some(custom_tab_el, |col, el| col.child(el))
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 5. 键盘映射工作台 (keyboard_remapper)
    //    - 修复无 id 历史规则编辑产生重复的 P0 Bug（id 优先 + idx 精准原地替换）
    //    - 5 项校验与冲突保护：系统保护键拦截 / shortcut 必须含修饰键 / 同域重复触发键拦截 /
    //      CapsLock 单键与超键层冲突告警+一键关闭 / Esc 绑定窗口管理安全提示
    //    - 源触发键、目标单键/组合键、透传白名单全量接入内联录键器
    //    - Builtin 接入完整 51 命令 + 5 分类搜索 + #39/#40 布局/工作区联动
    //    - 分应用与排除应用直开 WindowPicker；CapsLock 页签就近展示超键层摘要快捷控制
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_keyboard_remapper_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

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
            "可选命令参数（切换分屏布局或启动工作区时自动填入）",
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
        let caps_layer_enabled = rm_dom
            .and_then(|v| v.pointer("/capsLayer/enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let caps_tap_action = rm_dom
            .and_then(|v| v.pointer("/capsLayer/tapAction"))
            .and_then(Value::as_str)
            .unwrap_or("toggle_caps")
            .to_string();
        let caps_shift_native = rm_dom
            .and_then(|v| v.pointer("/capsLayer/shiftCapsTogglesNative"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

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

        // 冲突检测 #4：单键映射包含 CapsLock 且 capsLayer.enabled == true
        let capslock_single_conflict = caps_layer_enabled
            && scope_key_rules.iter().any(|r| {
                let en = r.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                let trig = r
                    .get("trigger")
                    .or_else(|| r.get("key"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                en && (trig.eq_ignore_ascii_case("CapsLock") || trig.eq_ignore_ascii_case("Caps"))
            });

        // 冲突/安全检测 #5：表单内正在将 Esc 绑定到窗口管理内置命令
        let live_from_key = self.lazy_input(super::LazyInputSlot::RmFromKey).read(cx).value().trim().to_string();
        let live_to_bid = self.lazy_input(super::LazyInputSlot::RmToVal).read(cx).value().trim().parse::<i64>().unwrap_or(-1);
        let esc_wm_warning = self.rm_new_rule_open
            && self.rm_new_action_type == "builtin"
            && (live_from_key.eq_ignore_ascii_case("Esc") || live_from_key.eq_ignore_ascii_case("Escape"))
            && live_to_bid >= 0
            && is_window_management_command(live_to_bid as usize);

        // 提前构建内置功能选择器（避免在 closure 中重复借用 &mut self）
        let rm_to_inp_clone = self.lazy_input(super::LazyInputSlot::RmToVal).clone();
        let rm_builtin_picker_el = if self.rm_new_rule_open && self.rm_new_action_type == "builtin" {
            Some(self.render_builtin_command_picker(
                "rm",
                live_to_bid,
                Some(&rm_cmd_param_inp),
                Some(&rm_to_inp_clone),
                Some(&rm_label_inp),
                None,
                None,
                pal,
                window,
                cx,
            ))
        } else {
            None
        };

        let rec_from = self.inline_hotkey_target.as_deref() == Some("rm-from");
        let rec_to = self.inline_hotkey_target.as_deref() == Some("rm-to");
        let rec_pt = self.inline_hotkey_target.as_deref() == Some("rm-pt");
        let domains_for_list = self.domains.clone();

        let presets: &[(&'static str, &'static str, &'static str)] = &[
            ("arrows_ijkl", "经典 IJKL 方向层", "CapsLock + I/J/K/L 上左下右，贴合右手自然落位"),
            ("arrows_vim", "Vim HJKL 方向层", "CapsLock + H/J/K/L 左下上右，专业编辑器肌肉记忆"),
            ("arrows_esdf", "人体工学 ESDF 方向层", "CapsLock + E/S/D/F 左手单手操控方向，兼容游戏手型"),
        ];

        fn build_remap_rules_patch(
            s_idx: usize,
            tab: &str,
            next_rules: Vec<Value>,
            profs: &[Value],
        ) -> Value {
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
            // 熔断保护告警条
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
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.danger)
                                                .child("键盘映射安全熔断器已触发（连续钩子异常），引擎已自动保护性暂停"),
                                        ),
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
            // 校验保护 #4：CapsLock 单键映射与 CapsLock 超键层冲突告警横幅 + 一键关闭按钮
            .when(capslock_single_conflict, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(14.0))
                        .border_color(pal.warning)
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .items_center()
                                        .child(lucide_svg("circle-alert", 16.0).text_color(pal.warning))
                                        .child(
                                            v_flex()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child("检测到 CapsLock 单键映射与 CapsLock 超键层同时启用"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_secondary)
                                                        .child("CapsLock 超键层会优先拦截 CapsLock 按键，导致单键映射无法触发；建议关闭超键层或停用该单键规则。"),
                                                ),
                                        ),
                                )
                                .child(
                                    std_button("rm-disable-caps-layer-btn", "一键关闭 CapsLock 层", BTN_H_COMPACT)
                                        .primary()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let dom = this
                                                .domains
                                                .entry("keyboard_remapper".into())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "capsLayer.enabled", json!(false));
                                            this.invoke_host_action_and_refresh(
                                                "keyboardRemapper.updateSettings",
                                                json!({ "capsLayer": { "enabled": false } }),
                                                "已关闭 CapsLock 超键层，单键映射现已正常生效",
                                                "keyboard_remapper",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // 1. 作用域切换栏（全局 + 分应用覆写 + WindowPicker 拾取）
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
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("规则作用范围（全局 + 分应用覆写）"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child("为特定软件配置独立键位（如 VS Code / 浏览器 / IDE），同触发键自动优先于全局规则"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(
                                        std_button("rm-prof-winpicker", "从屏幕抓取 / 选择应用", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("crosshair"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_window_picker_modal(
                                                    "rm_profile",
                                                    "选择分应用键位配置目标进程",
                                                    cx,
                                                );
                                            })),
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
                                    this.ui_strings.remove("rm_editing_idx");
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
                                    this.ui_strings.remove("rm_editing_idx");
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
                                        .child(div().text_size(px(crate::typography::TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).child(pname))
                                        .child(micro_tag(pproc, false, pal)),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(if pen { "配置已启用" } else { "配置已暂停" }),
                                        )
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
                                                this.ui_strings.remove("rm_editing_idx");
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
                    // 内联添加应用配置表单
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
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child("快速点选当前正在运行的窗口进程："),
                                            )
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
                                        .w_full()
                                        .min_w_0()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row().items_center())
                                        .gap(px(8.0))
                                        .child(div().flex_1().min_w_0().child(Input::new(&rm_prof_name_inp).cleanable(true)))
                                        .child(div().flex_1().min_w_0().child(Input::new(&rm_prof_proc_inp).cleanable(true)))
                                        .child(
                                            std_button("rm-prof-save-new", "创建配置", BTN_H_STANDARD)
                                                .flex_shrink_0()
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
            // 2. 三大规则页签 + CapsLock 摘要快捷控制 + 预设 + 全量规则 CRUD 表单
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
                                        this.ui_strings.remove("rm_editing_idx");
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
                                    this.ui_strings.remove("rm_editing_idx");
                                    if this.rm_new_rule_open {
                                        this.rm_new_action_type = "key";
                                        this.rm_new_only_no_mod = false;
                                        this.rm_new_prog_hide = true;
                                        this.rm_new_prog_admin = false;
                                        this.lazy_input(super::LazyInputSlot::RmFromKey).update(cx, |s, cx| s.set_value("", window, cx));
                                        this.lazy_input(super::LazyInputSlot::RmToVal).update(cx, |s, cx| s.set_value("", window, cx));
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
                    // CapsLock 超键层独立核心控制（与 Schema 已去重的 3 项完美衔接：enabled / tapAction / shiftCapsTogglesNative）
                    .when(active_tab == "caps", |col| {
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(11.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(8.0))
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(10.0))
                                        .child(
                                            h_flex()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(lucide_svg("keyboard", 14.0).flex_shrink_0().text_color(pal.accent_text))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child("CapsLock 超键引导层核心控制"),
                                                )
                                                .child(micro_tag(
                                                    if caps_layer_enabled { "已开启" } else { "已关闭" },
                                                    caps_layer_enabled,
                                                    pal,
                                                )),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_shrink_0()
                                                .gap(px(12.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    h_flex()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(
                                                            Switch::new("rm-caps-quick-en")
                                                                .checked(caps_layer_enabled)
                                                                .on_change(cx.listener(|this, checked, _, cx| {
                                                                    let dom = this.domains.entry("keyboard_remapper".into()).or_insert_with(|| json!({}));
                                                                    write_dotted_value(dom, "capsLayer.enabled", json!(*checked));
                                                                    this.invoke_host_action_and_refresh(
                                                                        "keyboardRemapper.updateSettings",
                                                                        json!({ "capsLayer": { "enabled": *checked } }),
                                                                        if *checked { "已启用 CapsLock 超键层" } else { "已关闭 CapsLock 超键层" },
                                                                        "keyboard_remapper",
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                        .child(div().text_size(px(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child("启用超键层")),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(
                                                            Switch::new("rm-caps-quick-shift")
                                                                .checked(caps_shift_native)
                                                                .on_change(cx.listener(|this, checked, _, cx| {
                                                                    let dom = this.domains.entry("keyboard_remapper".into()).or_insert_with(|| json!({}));
                                                                    write_dotted_value(dom, "capsLayer.shiftCapsTogglesNative", json!(*checked));
                                                                    this.invoke_host_action_and_refresh(
                                                                        "keyboardRemapper.updateSettings",
                                                                        json!({ "capsLayer": { "shiftCapsTogglesNative": *checked } }),
                                                                        "已更新 Shift+CapsLock 保留原生大写设定",
                                                                        "keyboard_remapper",
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                        .child(div().text_size(px(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child("Shift+Caps 保留原生大写")),
                                                ),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(div().text_size(px(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child("轻点短按 CapsLock 行为："))
                                        .child(
                                            segmented_track(pal).children(
                                                [
                                                    ("toggle_caps", "切换大写锁定"),
                                                    ("esc", "发送 Esc 键"),
                                                    ("none", "无动作 (纯修饰层)"),
                                                ]
                                                .into_iter()
                                                .map(|(tid, tlbl)| {
                                                    let next_tap = tid.to_string();
                                                    segmented_item(
                                                        SharedString::from(format!("rm-caps-tap-{tid}")),
                                                        tlbl,
                                                        caps_tap_action == tid,
                                                        24.0,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let dom = this.domains.entry("keyboard_remapper".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "capsLayer.tapAction", json!(next_tap));
                                                        this.invoke_host_action_and_refresh(
                                                            "keyboardRemapper.updateSettings",
                                                            json!({ "capsLayer": { "tapAction": next_tap } }),
                                                            format!("已将轻点 CapsLock 行为设为：{tlbl}"),
                                                            "keyboard_remapper",
                                                            cx,
                                                        );
                                                    }))
                                                }),
                                            ),
                                        ),
                                ),
                        )
                    })
                    // 全局 CapsLock 3 套一键方向键预设
                    .when(active_tab == "caps" && scope_idx == 0, |col| {
                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child("CapsLock 超键方向层一键预设"),
                                )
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
                                                        .child(div().text_size(px(crate::typography::TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).child(*title))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .whitespace_normal()
                                                                .child(*desc),
                                                        ),
                                                )
                                                .child(
                                                    std_button(
                                                        SharedString::from(format!("rm-pre-{pid}")),
                                                        "套用此预设",
                                                        BTN_H_COMPACT,
                                                    )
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
                    // 完整新增 / 编辑规则表单（接入录键器 + 动态内置命令数 + 5 项校验保护 + 无 id 索引修复）
                    .when(self.rm_new_rule_open, |col| {
                        let is_edit = self.rm_editing_rule_id.is_some();
                        let cur_ttype = self.rm_new_action_type;
                        let rm_builtin_label = format!("内置命令 ({})", Self::active_builtin_command_count());
                        let target_types: &[(&'static str, &str)] = &[
                            ("key", "单键"),
                            ("combo", "组合键"),
                            ("builtin", rm_builtin_label.as_str()),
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
                                .p(px(14.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.accent_border)
                                .gap(px(10.0))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(if is_edit { "编辑键盘映射规则" } else { "新增键盘映射规则" }),
                                        )
                                        .child(
                                            std_button("rm-form-cancel", "取消", BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.rm_new_rule_open = false;
                                                    this.rm_editing_rule_id = None;
                                                    this.ui_strings.remove("rm_editing_idx");
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                // 触发键输入 + 一键录键器 + 常用快速触发键芯片
                                .child(
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(match active_tab {
                                                    "key" => "源触发单键（例如 CapsLock / Insert / RAlt）",
                                                    "shortcut" => "源触发组合键（必须包含 Ctrl/Alt/Shift/Win 至少 1 个修饰键）",
                                                    _ => "按住 CapsLock 后按下的触发键（例如 I / J / K / L / Space）",
                                                }),
                                        )
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::RmFromKey)).cleanable(true)))
                                                .child(
                                                    std_button(
                                                        "rm-rec-from",
                                                        if rec_from { "请按键... (Esc取消)" } else { "录制触发键" },
                                                        BTN_H_STANDARD,
                                                    )
                                                    .flex_shrink_0()
                                                    .when(rec_from, |b| b.primary())
                                                    .when(!rec_from, |b| b.outline())
                                                    .icon(t3k_btn_icon("keyboard"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if this.inline_hotkey_target.as_deref() == Some("rm-from") {
                                                            this.cancel_hotkey_recording(cx);
                                                        } else {
                                                            this.begin_inline_hotkey_recording("rm-from", tab_now != "shortcut", cx);
                                                        }
                                                    })),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(quick_triggers.iter().enumerate().map(|(qi, k)| {
                                                    let k_str = *k;
                                                    clickable_kbd_preset_pill(
                                                        SharedString::from(format!("rm-qtrig-{qi}")),
                                                        k_str,
                                                        false,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.lazy_input(super::LazyInputSlot::RmFromKey).update(cx, |s, cx| s.set_value(k_str, window, cx));
                                                        cx.notify();
                                                    }))
                                                })),
                                        ),
                                )
                                // 校验提示 #5：Esc 绑定窗口管理内置命令安全提醒
                                .when(esc_wm_warning, |box_c| {
                                    box_c.child(notice_banner(
                                        "info",
                                        pal.warning,
                                        "安全提示：正在将 Esc 绑定至窗口管理命令",
                                        "Esc 在关闭弹窗、退出全屏和编辑器操作中使用极频繁；建议开启「仅无修饰键时触发」或改用快捷键组合（如 Alt+Esc）以避免误操作。",
                                        pal,
                                    ))
                                })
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
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child("仅单独按下时触发（同时按住 Ctrl/Alt/Shift/Win 时放行原键）"),
                                            ),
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
                                // 6 类目标参数输入区（均接入录键器 / 内置命令联动）
                                .child(match cur_ttype {
                                    "key" => v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::RmToVal)).cleanable(true)))
                                                .child(
                                                    std_button(
                                                        "rm-rec-to-key",
                                                        if rec_to { "请按键... (Esc取消)" } else { "录制目标单键" },
                                                        BTN_H_STANDARD,
                                                    )
                                                    .flex_shrink_0()
                                                    .when(rec_to, |b| b.primary())
                                                    .when(!rec_to, |b| b.outline())
                                                    .icon(t3k_btn_icon("keyboard"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this.inline_hotkey_target.as_deref() == Some("rm-to") {
                                                            this.cancel_hotkey_recording(cx);
                                                        } else {
                                                            this.begin_inline_hotkey_recording("rm-to", true, cx);
                                                        }
                                                    })),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(quick_target_keys.iter().enumerate().map(|(ki, k)| {
                                                    let k_str = *k;
                                                    clickable_kbd_preset_pill(
                                                        SharedString::from(format!("rm-qtk-{ki}")),
                                                        k_str,
                                                        true,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.lazy_input(super::LazyInputSlot::RmToVal).update(cx, |s, cx| s.set_value(k_str, window, cx));
                                                        cx.notify();
                                                    }))
                                                })),
                                        )
                                        .into_any_element(),
                                    "combo" => v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::RmToVal)).cleanable(true)))
                                                .child(
                                                    std_button(
                                                        "rm-rec-to-combo",
                                                        if rec_to { "请按键... (Esc取消)" } else { "录制组合键" },
                                                        BTN_H_STANDARD,
                                                    )
                                                    .flex_shrink_0()
                                                    .when(rec_to, |b| b.primary())
                                                    .when(!rec_to, |b| b.outline())
                                                    .icon(t3k_btn_icon("keyboard"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this.inline_hotkey_target.as_deref() == Some("rm-to") {
                                                            this.cancel_hotkey_recording(cx);
                                                        } else {
                                                            this.begin_inline_hotkey_recording("rm-to", false, cx);
                                                        }
                                                    })),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(quick_target_combos.iter().enumerate().map(|(ki, k)| {
                                                    let k_str = *k;
                                                    clickable_kbd_preset_pill(
                                                        SharedString::from(format!("rm-qtc-{ki}")),
                                                        k_str,
                                                        false,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.lazy_input(super::LazyInputSlot::RmToVal).update(cx, |s, cx| s.set_value(k_str, window, cx));
                                                        cx.notify();
                                                    }))
                                                })),
                                        )
                                        .into_any_element(),
                                    "builtin" => v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row())
                                                .gap(px(8.0))
                                                .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::RmToVal)).cleanable(true)))
                                                .child(div().flex_1().min_w_0().child(Input::new(&rm_cmd_param_inp).cleanable(true))),
                                        )
                                        .when_some(rm_builtin_picker_el, |c, el| c.child(el))
                                        .into_any_element(),
                                    "program" => v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(div().flex_1().min_w_0().child(Input::new(&rm_prog_path_inp).cleanable(true)))
                                                .child(
                                                    std_button("rm-prog-browse", "浏览...", BTN_H_STANDARD)
                                                        .flex_shrink_0()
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
                                                        .flex_shrink_0()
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
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row())
                                                .gap(px(8.0))
                                                .child(div().flex_1().min_w_0().child(Input::new(&rm_prog_args_inp).cleanable(true)))
                                                .child(div().flex_1().min_w_0().child(Input::new(&rm_prog_dir_inp).cleanable(true))),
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
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child("静默隐藏命令行黑框窗口"),
                                                        ),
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
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child("以管理员身份运行此程序"),
                                                        ),
                                                ),
                                        )
                                        .into_any_element(),
                                    "text" => v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(5.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child("触发时自动模拟键入的固定文本："),
                                        )
                                        .child(div().w_full().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::RmToVal)).cleanable(true)))
                                        .into_any_element(),
                                    _ => div()
                                        .px(px(10.0))
                                        .py(px(8.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.control_track)
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child("禁用屏蔽模式：触发该按键/快捷键时将直接吞没拦截，不向系统传递任何按键事件。")
                                        .into_any_element(),
                                })
                                // 备注 + 保存按钮（全量 5 项校验 + 无 id 规则原地替换修复）
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(div().flex_1().min_w_0().child(Input::new(&rm_label_inp).cleanable(true)))
                                        .child(
                                            std_button(
                                                "rm-save-new",
                                                if is_edit { "保存修改" } else { "添加规则" },
                                                BTN_H_STANDARD,
                                            )
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let trigger = this.lazy_input(super::LazyInputSlot::RmFromKey).read(cx).value().trim().to_string();
                                                if trigger.is_empty() {
                                                    this.toast_text = Some(("请填写或录制源触发键后再保存".into(), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                // 校验 #1：拦截系统安全保护组合键
                                                if is_protected_system_combo(&trigger) {
                                                    this.toast_text = Some((
                                                        format!("系统安全保护键 ({trigger}) 不可被重映射（Ctrl+Alt+Delete / Win+L 受 Windows 内核保护）"),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                // 校验 #2：shortcut 页签必须包含至少 1 个修饰键
                                                if tab_now == "shortcut" && !combo_has_modifier(&trigger) {
                                                    this.toast_text = Some((
                                                        "快捷键映射的触发键必须包含至少 1 个修饰键（Ctrl/Alt/Shift/Win）；单键重映射请切至「单键映射」页签".into(),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }

                                                // 解析正在编辑的目标索引（修复无 id 历史规则重复 Bug）
                                                let editing_id = this.rm_editing_rule_id.clone();
                                                let editing_idx_opt: Option<usize> = editing_id
                                                    .as_deref()
                                                    .and_then(|eid| {
                                                        if let Some(raw_i) = eid.strip_prefix("idx-") {
                                                            raw_i.parse::<usize>().ok()
                                                        } else {
                                                            rules_save.iter().position(|r| {
                                                                r.get("id").and_then(Value::as_str) == Some(eid)
                                                            })
                                                        }
                                                    })
                                                    .or_else(|| {
                                                        this.ui_strings
                                                            .get("rm_editing_idx")
                                                            .and_then(|s| s.parse::<usize>().ok())
                                                    })
                                                    .filter(|idx| *idx < rules_save.len());

                                                // 校验 #3：拦截同作用域重复触发键
                                                if let Some(dup_idx) = rules_save.iter().position(|r| {
                                                    r.get("trigger")
                                                        .or_else(|| r.get("key"))
                                                        .and_then(Value::as_str)
                                                        .map(|t| t.trim().eq_ignore_ascii_case(&trigger))
                                                        .unwrap_or(false)
                                                }) {
                                                    if editing_idx_opt != Some(dup_idx) {
                                                        this.toast_text = Some((
                                                            format!("当前作用域已存在触发键「{trigger}」的映射规则，请先编辑或删除旧规则"),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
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
                                                        let raw_val = this.lazy_input(super::LazyInputSlot::RmToVal).read(cx).value().trim().to_string();
                                                        let Ok(b_idx) = raw_val.parse::<i64>() else {
                                                            this.toast_text = Some((
                                                                "请从下方内置功能列表中选择一项有效命令".into(),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        };
                                                        if !(0..=MAX_BUILTIN_COMMAND_ID).contains(&b_idx) {
                                                            this.toast_text = Some((
                                                                "所选内置命令超出有效范围，请重新选择".into(),
                                                                true,
                                                            ));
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
                                                        let target_val = this.lazy_input(super::LazyInputSlot::RmToVal).read(cx).value().trim().to_string();
                                                        if target_val.is_empty() {
                                                            this.toast_text = Some(("请填写或录制目标按键、组合键或输出文本内容".into(), true));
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
                                                let unix_ms = std::time::SystemTime::now()
                                                    .duration_since(std::time::UNIX_EPOCH)
                                                    .map(|d| d.as_millis())
                                                    .unwrap_or(0);
                                                let final_id = editing_id
                                                    .filter(|eid| !eid.is_empty() && !eid.starts_with("idx-"))
                                                    .unwrap_or_else(|| format!("{tab_now}-custom-{unix_ms}"));
                                                if let Some(m) = rule_obj.as_object_mut() {
                                                    m.insert("id".into(), json!(final_id));
                                                }

                                                if let Some(pos) = editing_idx_opt {
                                                    let keep_en = next_rules[pos]
                                                        .get("enabled")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    if let Some(m) = rule_obj.as_object_mut() {
                                                        m.insert("enabled".into(), json!(keep_en));
                                                    }
                                                    next_rules[pos] = rule_obj;
                                                } else {
                                                    next_rules.push(rule_obj);
                                                }

                                                this.rm_editing_rule_id = None;
                                                this.ui_strings.remove("rm_editing_idx");
                                                this.lazy_input(super::LazyInputSlot::RmFromKey).update(cx, |s, cx| s.set_value("", window, cx));
                                                this.lazy_input(super::LazyInputSlot::RmToVal).update(cx, |s, cx| s.set_value("", window, cx));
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
                    // 真实规则列表（#39/#40 反查真实名 + 记录精准数组索引编辑）
                    .child(if active_rules.is_empty() {
                        div()
                            .py(px(12.0))
                            .text_size(px(crate::typography::TYPE_CAPTION))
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
                                let target_summary = format_remap_target_summary(rule, &domains_for_list);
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
                                                kbd_combo(&format!("Caps+{trig}"), pal)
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
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("rm-rule-sum-{s_idx_now}-{tab_now}-{i}")),
                                                    target_summary,
                                                    12.5,
                                                    FontWeight::SEMIBOLD,
                                                    if enabled { pal.text_primary } else { pal.text_muted },
                                                )
                                                .max_w(px(360.0))
                                                .into_any_element()
                                            })
                                            .when(ttype == "program" && prog_hide, |r| r.child(micro_tag("无黑框", false, pal)))
                                            .when(ttype == "program" && prog_admin, |r| r.child(micro_tag("管理员", false, pal)))
                                            .when(show_label, |r| {
                                                r.child(
                                                    truncated_text_with_tooltip(
                                                        SharedString::from(format!("rm-rule-lbl-{s_idx_now}-{tab_now}-{i}")),
                                                        format!("· {label}"),
                                                        12.0,
                                                        FontWeight::MEDIUM,
                                                        pal.text_muted,
                                                    )
                                                    .max_w(px(280.0)),
                                                )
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
                                                icon_button(
                                                    SharedString::from(format!("rm-ed-{s_idx_now}-{tab_now}-{i}")),
                                                    "pencil",
                                                    "编辑此规则",
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.rm_editing_rule_id = Some(if rid.is_empty() {
                                                        format!("idx-{i}")
                                                    } else {
                                                        rid.clone()
                                                    });
                                                    this.ui_strings.insert("rm_editing_idx".into(), i.to_string());
                                                    this.rm_new_rule_open = true;
                                                    this.rm_new_action_type = ttype_static;
                                                    this.rm_new_only_no_mod = only_no_mod;
                                                    this.rm_new_prog_hide = prog_hide;
                                                    this.rm_new_prog_admin = prog_admin;
                                                    this.lazy_input(super::LazyInputSlot::RmFromKey).update(cx, |s, cx| s.set_value(trig_ed.clone(), window, cx));
                                                    this.lazy_input(super::LazyInputSlot::RmToVal).update(cx, |s, cx| s.set_value(tval_ed.clone(), window, cx));
                                                    lbl_ed.update(cx, |s, cx| s.set_value(label_ed.clone(), window, cx));
                                                    cparam_ed.update(cx, |s, cx| s.set_value(cparam.clone(), window, cx));
                                                    ppath_ed.update(cx, |s, cx| s.set_value(prog_path.clone(), window, cx));
                                                    pargs_ed.update(cx, |s, cx| s.set_value(prog_args.clone(), window, cx));
                                                    pdir_ed.update(cx, |s, cx| s.set_value(prog_dir.clone(), window, cx));
                                                    this.scroll_main_to_top();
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
            // 3. 全局透传快捷键白名单（接入录键器）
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
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("全局透传快捷键白名单 ({pt_len})")),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child("白名单中的组合键将原样直通给系统或其他工具（如截图 F1 / QQ 截图 Ctrl+Alt+A），不被映射拦截"),
                            ),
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
                                    if already {
                                        combo.to_string()
                                    } else {
                                        format!("+ {combo}")
                                    },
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
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(div().flex_1().min_w_0().min_w(px(180.0)).child(Input::new(&rm_pt_inp).cleanable(true)))
                            .child(
                                std_button(
                                    "rm-rec-pt",
                                    if rec_pt { "请按键... (Esc取消)" } else { "录制快捷键" },
                                    BTN_H_STANDARD,
                                )
                                .flex_shrink_0()
                                .when(rec_pt, |b| b.primary())
                                .when(!rec_pt, |b| b.outline())
                                .icon(t3k_btn_icon("keyboard"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.inline_hotkey_target.as_deref() == Some("rm-pt") {
                                        this.cancel_hotkey_recording(cx);
                                    } else {
                                        this.begin_inline_hotkey_recording("rm-pt", true, cx);
                                    }
                                })),
                            )
                            .child(
                                std_button("rm-add-pt", "添加透传", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let combo = pt_in_save.read(cx).value().trim().to_string();
                                        if combo.is_empty() {
                                            this.toast_text = Some(("请录制或输入要加入透传白名单的快捷键".into(), true));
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
            // 4. 排除应用名单（直开 WindowPicker 含 3 秒前台拾取 + 22 预设）
            .child({
                let excl_len = excluded_apps.len();
                let has_excl = excl_len > 0;
                let excl_add = excluded_apps.clone();
                let excl_quick = excluded_apps.clone();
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
                                div()
                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("键盘映射排除应用名单 ({excl_len})")),
                            )
                            .child(
                                std_button("rm-excl-winpicker", "从屏幕抓取 / 选择应用", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("crosshair"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_window_picker_modal(
                                            "rm_excl",
                                            "选择键盘映射排除应用",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .when(!running_procs.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child("点击下方运行中进程一键加入排除名单："),
                                )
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
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(div().flex_1().min_w_0().child(Input::new(self.lazy_input(super::LazyInputSlot::RmExcl)).cleanable(true)))
                            .child(
                                std_button("rm-add-excl", "添加排除", BTN_H_STANDARD)
                                    .flex_shrink_0()
                                    .outline()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let p = normalize_exe_name(&this.lazy_input(super::LazyInputSlot::RmExcl).read(cx).value());
                                        if p.is_empty() {
                                            this.toast_text = Some(("请输入要排除的进程名（如 cs2.exe / mstsc.exe）".into(), true));
                                            cx.notify();
                                            return;
                                        }
                                        let mut next = excl_add.clone();
                                        if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                            next.push(p);
                                        }
                                        this.lazy_input(super::LazyInputSlot::RmExcl).update(cx, |s, cx| s.set_value("", window, cx));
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
                                .w_full()
                                .min_w_0()
                                .child(flat_divider(pal))
                                .children(excluded_apps.into_iter().enumerate().map(|(i, app)| {
                                    let app_rm = app.clone();
                                    let list_now = all_excl.clone();
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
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
                                                .child(
                                                    lucide_svg("shield", 13.5)
                                                        .flex_shrink_0()
                                                        .text_color(pal.text_muted),
                                                )
                                                .child(
                                                    truncated_text_with_tooltip(
                                                        SharedString::from(format!("rm-excl-app-{i}")),
                                                        app,
                                                        12.5,
                                                        FontWeight::MEDIUM,
                                                        pal.text_primary,
                                                    )
                                                    .flex_1(),
                                                ),
                                        )
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("rm-excl-del-{i}")),
                                                "移除排除应用",
                                                pal,
                                            )
                                            .flex_shrink_0()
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


    // ═════════════════════════════════════════════════════════════════════════
    // 6. 文件对话框增强 (dialog_enhancer) — 全量应用记忆 / 固定工作区 Pin / 目录浏览+别名 / 确认弹窗
    // ═════════════════════════════════════════════════════════════════════════
    pub(super) fn render_dialog_enhancer_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let favs = self.dialog_favorites.clone();
        let mems = self.dialog_app_memories.clone();
        let blist = self.dialog_blacklist.clone();
        let fixed_count = mems
            .iter()
            .filter(|m| m.get("isFixed").and_then(Value::as_bool).unwrap_or(false))
            .count();

        // 检测快捷跳转热键与内嵌路径搜索热键冲突（均非空且忽略大小写相同）
        let dlg_dom = self.domains.get("dialog");
        let quick_jump_hk = dlg_dom
            .and_then(|v| v.get("quickJumpHotkey"))
            .and_then(Value::as_str)
            .unwrap_or("Ctrl+G")
            .trim()
            .to_string();
        let inline_search_hk = dlg_dom
            .and_then(|v| v.get("inlineSearchHotkey"))
            .and_then(Value::as_str)
            .unwrap_or("Ctrl+Shift+G")
            .trim()
            .to_string();
        let hotkey_conflict = !quick_jump_hk.is_empty()
            && !inline_search_hk.is_empty()
            && quick_jump_hk.eq_ignore_ascii_case(&inline_search_hk);

        let blist_add = blist.clone();
        let blist_presets = blist.clone();
        let mem_count = mems.len();

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            // 0. 快捷跳转热键与内嵌搜索热键冲突预警
            .when(hotkey_conflict, |col| {
                col.child(notice_banner(
                    "circle-alert",
                    pal.warning,
                    "检测到对话框快捷键冲突",
                    format!(
                        "快捷跳转菜单与内嵌路径搜索均设为「{quick_jump_hk}」，在文件对话框内按下时可能互相抢占；建议在上方将其中一项修改为不同组合键。"
                    ),
                    pal,
                ))
            })
            // 1. 常用收藏目录（支持直接拖放本地文件夹/文件自动取父目录 + 浏览目录 + 完整路径悬停提示）
            .child(
                elevated_card(pal)
                    .id("dlg-fav-dropzone")
                    .p(px(16.0))
                    .gap(px(12.0))
                    .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, _, cx| {
                        let dropped = paths.paths();
                        if dropped.is_empty() {
                            return;
                        }
                        let mut existing_paths: Vec<String> = this
                            .dialog_favorites
                            .iter()
                            .filter_map(|f| {
                                f.as_str()
                                    .or_else(|| f.get("path").and_then(Value::as_str))
                                    .map(normalize_windows_path)
                            })
                            .filter(|s| !s.is_empty())
                            .collect();
                        let mut added: Vec<String> = Vec::new();
                        for p in dropped {
                            let target_dir = if p.is_dir() {
                                p.as_path()
                            } else if let Some(parent) = p.parent() {
                                parent
                            } else {
                                p.as_path()
                            };
                            let norm = normalize_windows_path(&target_dir.to_string_lossy());
                            if norm.is_empty() {
                                continue;
                            }
                            if !existing_paths.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                                existing_paths.push(norm.clone());
                                added.push(norm);
                            }
                        }
                        if added.is_empty() {
                            this.toast_text = Some((
                                "所拖放的目录均已在常用收藏夹中".into(),
                                false,
                            ));
                            cx.notify();
                            return;
                        }
                        this.dialog_favorites = existing_paths
                            .iter()
                            .map(|s| Value::String(s.clone()))
                            .collect();
                        let msg = if added.len() == 1 {
                            format!("已通过拖放收藏目录：{}", added[0])
                        } else {
                            format!("已通过拖放批量收藏 {} 个常用目录", added.len())
                        };
                        this.invoke_host_action_and_refresh(
                            "dialog.setFavorites",
                            json!({ "favorites": existing_paths }),
                            msg,
                            "dialog_enhancer",
                            cx,
                        );
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(format!("常用收藏目录 ({})", favs.len())),
                                            )
                                            .child(micro_tag("支持拖放文件夹", true, pal)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child("直接将本地文件夹（或文件自动取其父目录）拖进此卡片即可瞬间收藏，在打开/保存对话框一键直达"),
                                    ),
                            )
                            .child(
                                std_button("dlg-browse-fav-dir", "浏览目录", BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("folder-open"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some((
                                                "当前为独立预览模式，请手动输入路径或从主程序打开".into(),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let dirty = this.async_dirty.clone();
                                        call_rpc("settings", "dialog.browseDirectory", json!({}), move |v| {
                                            push_control_async("dlg_browse_fav", v, &dirty);
                                        });
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row().items_center())
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::DlgFavPath)).cleanable(true)),
                            )
                            .child(
                                std_button("dlg-add-fav", "添加收藏目录", BTN_H_STANDARD)
                                    .flex_shrink_0()
                                    .primary()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let raw_p = this.lazy_input(super::LazyInputSlot::DlgFavPath).read(cx).value().to_string();
                                        let norm_p = normalize_windows_path(&raw_p);
                                        if norm_p.is_empty() {
                                            this.toast_text = Some((
                                                "请输入或浏览选择一个有效目录路径".into(),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        this.lazy_input(super::LazyInputSlot::DlgFavPath)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        this.invoke_host_action_and_refresh(
                                            "dialog.addFavorite",
                                            json!({ "path": norm_p }),
                                            format!("已收藏目录：{norm_p}"),
                                            "dialog_enhancer",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(if favs.is_empty() {
                        notice_banner(
                            "star",
                            pal.text_muted,
                            "暂未添加收藏文件夹",
                            "直接从资源管理器拖放文件夹到此卡片，或点击「浏览目录」添加；后续在任意文件对话框按中键或点击浮条即可秒切。",
                            pal,
                        )
                    } else {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .child(flat_divider(pal))
                            .children(favs.into_iter().enumerate().map(|(i, f)| {
                                let path_str = f
                                    .as_str()
                                    .or_else(|| f.get("path").and_then(Value::as_str))
                                    .unwrap_or("")
                                    .to_string();
                                let rm_path = path_str.clone();
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .min_h(px(38.0))
                                    .py(px(5.0))
                                    .px(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("folder", 14.5)
                                                    .flex_shrink_0()
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("dlg-fav-path-{i}")),
                                                    path_str,
                                                    12.4,
                                                    FontWeight::MEDIUM,
                                                    pal.text_primary,
                                                )
                                                .flex_1(),
                                            ),
                                    )
                                    .child(
                                        flat_trash_button(
                                            SharedString::from(format!("dlg-fav-del-{i}")),
                                            "移除此收藏目录",
                                            pal,
                                        )
                                        .flex_shrink_0()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "dialog.removeFavorite",
                                                json!({ "path": rm_path }),
                                                "已移除收藏目录",
                                                "dialog_enhancer",
                                                cx,
                                            );
                                        })),
                                    )
                            }))
                    }),
            )
            // 2. 应用独立目录记忆与固定工作区（全量无截断 + Pin/Unpin + 最近使用时间 + 确认弹窗清空）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(format!("应用专属路径记忆 ({mem_count})")),
                                            )
                                            .when(fixed_count > 0, |r| {
                                                r.child(micro_tag(
                                                    format!("已固定 {fixed_count} 项"),
                                                    true,
                                                    pal,
                                                ))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child("全量展示所有已学习应用的上次目录；点击「固定工作区」后，该软件每次弹出文件框都将优先锁定在此目录"),
                                    ),
                            )
                            .child(
                                std_button("dlg-clear-mems", "清空全部记忆", BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .disabled(mem_count == 0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_confirm_modal(
                                            "确认清空全部应用路径记忆",
                                            format!(
                                                "将清除全部 {mem_count} 条应用历史目录及固定工作区记录（不影响上方手动添加的收藏目录）。此操作不可撤销，确定继续？"
                                            ),
                                            "确认清空",
                                            true,
                                            "dialog.clearAppMemories",
                                            json!({}),
                                            "已清空全部应用路径记忆",
                                            "dialog_enhancer",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(if mems.is_empty() {
                        notice_banner(
                            "history",
                            pal.text_muted,
                            "暂无已记录的应用路径记忆",
                            "当您在 Photoshop、Word、微信、浏览器等软件中使用「打开 / 保存」对话框并切换目录后，将自动沉淀于此并支持一键固定工作区。",
                            pal,
                        )
                    } else {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .child(flat_divider(pal))
                            .children(mems.into_iter().enumerate().map(|(i, m)| {
                                let proc_name = m
                                    .get("processName")
                                    .or_else(|| m.get("appName"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("unknown.exe")
                                    .to_string();
                                let last_path = m
                                    .get("lastPath")
                                    .or_else(|| m.get("path"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let fixed_ws = m
                                    .get("fixedWorkspace")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let is_fixed = m
                                    .get("isFixed")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let last_ts = m
                                    .get("lastUsedTimestamp")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(0);
                                let ts_label = format_unix_timestamp(last_ts);
                                // 优先展示 fixedWorkspace，否则展示 lastPath
                                let display_path = if !fixed_ws.is_empty() {
                                    fixed_ws.clone()
                                } else {
                                    last_path.clone()
                                };
                                let pin_target_path = if is_fixed {
                                    String::new()
                                } else if !fixed_ws.is_empty() {
                                    fixed_ws.clone()
                                } else {
                                    last_path.clone()
                                };
                                let proc_pin = proc_name.clone();
                                let proc_del = proc_name.clone();
                                let next_fixed = !is_fixed;
                                let display_path_text = if display_path.is_empty() {
                                    "（暂无记录路径）".to_string()
                                } else {
                                    display_path
                                };

                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col().items_start())
                                    .when(!is_narrow, |d| d.flex_row().items_center().justify_between())
                                    .py(px(8.0))
                                    .px(px(8.0))
                                    .gap(px(10.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .w_full()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap(px(3.0))
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        lucide_svg(
                                                            if is_fixed { "pin" } else { "app-window" },
                                                            13.5,
                                                        )
                                                        .flex_shrink_0()
                                                        .text_color(if is_fixed {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_muted
                                                        }),
                                                    )
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!("dlg-mem-proc-{i}")),
                                                            proc_name,
                                                            12.6,
                                                            FontWeight::SEMIBOLD,
                                                            pal.text_primary,
                                                        ),
                                                    )
                                                    .when(is_fixed, |r| {
                                                        r.child(micro_tag("已固定工作区", true, pal))
                                                    })
                                                    .when(!ts_label.is_empty(), |r| {
                                                        r.child(
                                                            h_flex()
                                                                .flex_shrink_0()
                                                                .gap(px(4.0))
                                                                .items_center()
                                                                .child(
                                                                    lucide_svg("clock", 11.5)
                                                                        .flex_shrink_0()
                                                                        .text_color(pal.text_muted),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(pal.text_muted)
                                                                        .child(ts_label),
                                                                ),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("dlg-mem-path-{i}")),
                                                    display_path_text,
                                                    12.0,
                                                    FontWeight::MEDIUM,
                                                    pal.text_secondary,
                                                )
                                                .w_full(),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_shrink_0()
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("dlg-mem-pin-{i}")),
                                                    if is_fixed { "取消固定" } else { "固定工作区" },
                                                    BTN_H_COMPACT,
                                                )
                                                .flex_shrink_0()
                                                .when(is_fixed, |b| b.primary())
                                                .when(!is_fixed, |b| b.outline())
                                                .icon(t3k_btn_icon("pin"))
                                                .disabled(!is_fixed && pin_target_path.is_empty())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "dialog.setAppFixedWorkspace",
                                                        json!({
                                                            "processName": proc_pin,
                                                            "workspacePath": pin_target_path,
                                                            "isFixed": next_fixed,
                                                            "appName": proc_pin,
                                                            "path": pin_target_path,
                                                            "fixed": next_fixed,
                                                        }),
                                                        if next_fixed {
                                                            format!("已为 {proc_pin} 固定专属工作区")
                                                        } else {
                                                            format!("已取消 {proc_pin} 的固定工作区")
                                                        },
                                                        "dialog_enhancer",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                flat_trash_button(
                                                    SharedString::from(format!("dlg-mem-del-{i}")),
                                                    "删除该应用路径记忆",
                                                    pal,
                                                )
                                                .flex_shrink_0()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "dialog.removeAppMemory",
                                                        json!({ "processName": proc_del }),
                                                        format!("已删除 {proc_del} 的路径记忆"),
                                                        "dialog_enhancer",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                    }),
            )
            // 3. 进程排除黑名单（多进程拆分去重 + 原生屏幕准星抓窗 + 运行窗口/预设拾取 + 常用软件一键加入）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(format!("对话框助手进程黑名单 ({})", blist.len())),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child("列入黑名单的软件弹出文件对话框时完全保持原生行为；支持分号/逗号批量录入或直接准星抓取窗口"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        std_button("dlg-bl-screen-pick", "屏幕准星抓窗", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("crosshair"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.start_native_screen_window_pick("dlg_blacklist", cx);
                                            })),
                                    )
                                    .child(
                                        std_button("dlg-bl-winpicker", "从运行窗口 / 预设添加", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("app-window"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_window_picker_modal(
                                                    "dlg_blacklist",
                                                    "选择对话框助手排除应用",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::DlgBlacklist)).cleanable(true)),
                            )
                            .child(
                                std_button("dlg-add-bl", "添加排除进程", BTN_H_STANDARD)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let raw_val = this.lazy_input(super::LazyInputSlot::DlgBlacklist).read(cx).value().to_string();
                                        let parsed = parse_multi_process_names(&raw_val);
                                        if parsed.is_empty() {
                                            this.toast_text = Some((
                                                "请输入要排除的进程名（支持 ; / , 分隔批量添加，如 photoshop.exe; wechat.exe）".into(),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let mut next = blist_add.clone();
                                        let mut added: Vec<String> = Vec::new();
                                        for p in parsed {
                                            if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                                next.push(p.clone());
                                                added.push(p);
                                            }
                                        }
                                        this.lazy_input(super::LazyInputSlot::DlgBlacklist)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        if added.is_empty() {
                                            this.toast_text = Some(("所输入的进程均已在对话框黑名单中".into(), false));
                                            cx.notify();
                                            return;
                                        }
                                        this.dialog_blacklist = next.clone();
                                        let toast_msg = if added.len() == 1 {
                                            format!("已将 {} 加入对话框黑名单", added[0])
                                        } else {
                                            format!("已批量将 {} 个进程加入对话框黑名单", added.len())
                                        };
                                        this.invoke_host_action_and_refresh(
                                            "dialog.setBlacklist",
                                            json!({ "blacklist": next }),
                                            toast_msg,
                                            "dialog_enhancer",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    // 常用应用快速切换排除芯片（复用 COMMON_APP_PRESETS 单一事实源）
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(6.0))
                            .flex_wrap()
                            .items_center()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child("常用应用快速加入："),
                            )
                            .children(COMMON_APP_PRESETS.iter().take(8).enumerate().map(|(pi, app)| {
                                let proc_s = app.process;
                                let already = blist_presets
                                    .iter()
                                    .any(|x| x.eq_ignore_ascii_case(proc_s));
                                let bl_now = blist_presets.clone();
                                selectable_chip(
                                    SharedString::from(format!("dlg-bl-preset-{pi}")),
                                    format!("{} ({})", app.label, proc_s),
                                    already,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = bl_now.clone();
                                    if already {
                                        next.retain(|x| !x.eq_ignore_ascii_case(proc_s));
                                    } else {
                                        next.push(proc_s.to_string());
                                    }
                                    this.invoke_host_action_and_refresh(
                                        "dialog.setBlacklist",
                                        json!({ "blacklist": next }),
                                        if already {
                                            format!("已移出黑名单：{proc_s}")
                                        } else {
                                            format!("已加入黑名单：{proc_s}")
                                        },
                                        "dialog_enhancer",
                                        cx,
                                    );
                                }))
                            })),
                    )
                    .when(!blist.is_empty(), |col| {
                        let all_bl = blist.clone();
                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .children(blist.into_iter().enumerate().map(|(i, proc_name)| {
                                    let p_rm = proc_name.clone();
                                    let cur_list = all_bl.clone();
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .h(px(34.0))
                                        .px(px(8.0))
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
                                                .child(
                                                    lucide_svg("shield", 13.5)
                                                        .flex_shrink_0()
                                                        .text_color(pal.text_muted),
                                                )
                                                .child(
                                                    truncated_text_with_tooltip(
                                                        SharedString::from(format!("dlg-bl-proc-{i}")),
                                                        proc_name,
                                                        12.5,
                                                        FontWeight::MEDIUM,
                                                        pal.text_primary,
                                                    )
                                                    .flex_1(),
                                                ),
                                        )
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("dlg-bl-del-{i}")),
                                                "移出黑名单",
                                                pal,
                                            )
                                            .flex_shrink_0()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = cur_list.clone();
                                                next.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                                this.invoke_host_action_and_refresh(
                                                    "dialog.setBlacklist",
                                                    json!({ "blacklist": next }),
                                                    format!("已将 {p_rm} 移出对话框黑名单"),
                                                    "dialog_enhancer",
                                                    cx,
                                                );
                                            })),
                                        )
                                })),
                        )
                    }),
            )
    }

    // ═════════════════════════════════════════════════════════════════════════
    // 7. 文件占用解锁 (file_locksmith) — 清爽拖放即时诊断台 + 文件/文件夹双检入口
    // ═════════════════════════════════════════════════════════════════════════
    pub(super) fn render_file_locksmith_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let manual_path_inp = self.get_or_create_input(
            "fl-manual-path",
            "粘贴或输入被占用文件 / 文件夹完整路径（自动清理引号）...",
            window,
            cx,
        );
        let manual_path_for_btn = manual_path_inp.clone();
        let manual_path_for_drop = manual_path_inp.clone();

        let fl_dom = self.domains.get("file_locksmith");
        let shell_enabled = fl_dom
            .and_then(|v| v.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let shift_only = fl_dom
            .and_then(|v| v.get("shiftOnly"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        elevated_card(pal)
            .id("fl-instant-dropzone")
            .p(px(16.0))
            .gap(px(12.0))
            .on_drop(cx.listener(move |this, paths: &gpui_kit::ExternalPaths, window, cx| {
                let Some(first) = paths.paths().first() else {
                    return;
                };
                let norm = normalize_windows_path(&first.to_string_lossy());
                if norm.is_empty() {
                    return;
                }
                let fill = norm.clone();
                manual_path_for_drop.update(cx, |s, cx| s.set_value(fill, window, cx));
                this.invoke_host_action(
                    "system.openFileLocksmith",
                    json!({ "path": norm }),
                    format!("已开始检测占用进程：{norm}"),
                    cx,
                );
            }))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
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
                                div()
                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("文件占用即时诊断台"),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child("当文件或文件夹无法删除、重命名或移动时，快速揪出占用进程并安全解除锁定"),
                            ),
                    )
                    .child(if shell_enabled {
                        calm_dot_badge(
                            if shift_only {
                                "右键菜单已开启 · Shift+右键"
                            } else {
                                "右键菜单已开启 · 直接显示"
                            },
                            pal.success,
                            pal,
                        )
                    } else {
                        calm_dot_badge("右键菜单未开启", pal.text_muted, pal)
                    }),
            )
            // GPUI 原生拖放热区
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .p(px(14.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.accent_border)
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .size(px(36.0))
                            .flex_shrink_0()
                            .rounded(px(10.0))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(lucide_svg("lock-open", 17.0).text_color(pal.accent_text)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child("将无法删除的文件或文件夹直接拖放至此处，或点击下方按钮选择，立即揪出占用进程"),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child("松手即自动扫描全部锁定句柄与关联进程，无需先开启系统右键菜单"),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row().items_center())
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&manual_path_inp).cleanable(true)),
                    )
                    .child(
                        std_button("fl-inspect-manual", "检测占用", BTN_H_STANDARD)
                            .flex_shrink_0()
                            .primary()
                            .icon(t3k_btn_icon("lock-open"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let raw = manual_path_for_btn.read(cx).value().to_string();
                                let norm = normalize_windows_path(&raw);
                                if norm.is_empty() {
                                    this.toast_text = Some((
                                        "请先拖放、选择或输入要检测的文件/文件夹路径".into(),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                this.invoke_host_action(
                                    "system.openFileLocksmith",
                                    json!({ "path": norm }),
                                    format!("已打开文件占用解锁检测器：{norm}"),
                                    cx,
                                );
                            })),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        std_button("fl-pick-file", "选择文件检测", BTN_H_STANDARD)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("file"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some((
                                        "当前为独立预览模式，请从 Tools3000 主程序打开以选择文件".into(),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let q_act = this.pending_action_results.clone();
                                let dirty = this.async_dirty.clone();
                                call_rpc(
                                    "settings",
                                    "system.browseFileLocksmithTarget",
                                    json!({ "folder": false }),
                                    move |v| {
                                        if let Ok(mut g) = q_act.lock() {
                                            g.push(("_file_locksmith_browse".into(), v));
                                        }
                                        dirty.store(true, Ordering::Release);
                                    },
                                );
                            })),
                    )
                    .child(
                        std_button("fl-pick-folder", "选择文件夹检测", BTN_H_STANDARD)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("folder-open"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some((
                                        "当前为独立预览模式，请从 Tools3000 主程序打开以选择文件夹".into(),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let q_act = this.pending_action_results.clone();
                                let dirty = this.async_dirty.clone();
                                call_rpc(
                                    "settings",
                                    "system.browseFileLocksmithTarget",
                                    json!({ "folder": true }),
                                    move |v| {
                                        if let Ok(mut g) = q_act.lock() {
                                            g.push(("_file_locksmith_browse".into(), v));
                                        }
                                        dirty.store(true, Ordering::Release);
                                    },
                                );
                            })),
                    ),
            )
    }

    // ═════════════════════════════════════════════════════════════════════════
    // 8. 按键回显 (keycast) — 6 方位实时样式联动微预览舞台
    // ═════════════════════════════════════════════════════════════════════════
    pub(super) fn render_keycast_stage(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let kdom = self.domains.get("keycast");
        let cur_pos = kdom
            .and_then(|v| v.get("position"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(if self.keycast_position.is_empty() {
                "bottom_center"
            } else {
                self.keycast_position.as_str()
            })
            .to_string();
        let font_size = kdom
            .and_then(|v| v.get("fontSize"))
            .and_then(Value::as_i64)
            .unwrap_or(36)
            .clamp(12, 64);
        let opacity = kdom
            .and_then(|v| v.get("opacity"))
            .and_then(Value::as_i64)
            .unwrap_or(80)
            .clamp(20, 100);
        let mod_opacity = kdom
            .and_then(|v| v.get("modifierKeycapOpacity"))
            .and_then(Value::as_i64)
            .unwrap_or(50)
            .clamp(0, 100);
        let bg_str = kdom
            .and_then(|v| v.get("backgroundColor"))
            .and_then(Value::as_str)
            .unwrap_or("#1c1c22");
        let txt_str = kdom
            .and_then(|v| v.get("textColor"))
            .and_then(Value::as_str)
            .unwrap_or("#FFFFFF");
        let mod_bg_str = kdom
            .and_then(|v| v.get("modifierKeycapColor"))
            .and_then(Value::as_str)
            .unwrap_or("auto");
        let mod_txt_str = kdom
            .and_then(|v| v.get("modifierTextColor"))
            .and_then(Value::as_str)
            .unwrap_or("auto");

        // 实时颜色与对比度计算（1:1 对齐真实 Keycast 渲染逻辑，全部经 Per-Monitor ICC 校色）
        let accent_hex = pal.accent_hex;
        let bg_hex = parse_hex_color(bg_str).unwrap_or(0x1C1C22);
        let bg_alpha = ((opacity * 255) / 100).clamp(51, 255) as u8;
        let capsule_bg = hex_alpha(bg_hex, bg_alpha);

        let txt_hex = if txt_str.trim().eq_ignore_ascii_case("auto") {
            accent_hex
        } else {
            parse_hex_color(txt_str).unwrap_or(0xFFFFFF)
        };
        let key_fg = calibrated_rgb(txt_hex);

        let mod_bg_hex = if mod_bg_str.trim().eq_ignore_ascii_case("auto") {
            accent_hex
        } else {
            parse_hex_color(mod_bg_str).unwrap_or(accent_hex)
        };
        let mod_bg_alpha = ((mod_opacity * 255) / 100).clamp(18, 255) as u8;
        let mod_cap_bg = hex_alpha(mod_bg_hex, mod_bg_alpha);

        let mod_txt_auto = mod_txt_str.trim().eq_ignore_ascii_case("auto");
        let mod_txt_hex = if mod_txt_auto {
            // 当修饰键底色半透明较低时与胶囊底色混合估算亮度，确保反色可读性
            let blend_r = (((mod_bg_hex >> 16) & 0xFF) as f32 * (mod_opacity as f32 / 100.0)
                + ((bg_hex >> 16) & 0xFF) as f32 * (1.0 - mod_opacity as f32 / 100.0))
                as u32;
            let blend_g = (((mod_bg_hex >> 8) & 0xFF) as f32 * (mod_opacity as f32 / 100.0)
                + ((bg_hex >> 8) & 0xFF) as f32 * (1.0 - mod_opacity as f32 / 100.0))
                as u32;
            let blend_b = ((mod_bg_hex & 0xFF) as f32 * (mod_opacity as f32 / 100.0)
                + (bg_hex & 0xFF) as f32 * (1.0 - mod_opacity as f32 / 100.0))
                as u32;
            let blended_hex = ((blend_r.min(255)) << 16)
                | ((blend_g.min(255)) << 8)
                | (blend_b.min(255));
            contrast_text_hex_for_bg(blended_hex)
        } else {
            parse_hex_color(mod_txt_str).unwrap_or(0xFFFFFF)
        };
        let mod_cap_fg = calibrated_rgb(mod_txt_hex);

        // 字号在微预览画布内按比例平滑映射（严守 >= 11.8px 排版红线且确保 6 方位角贴合不拥挤）
        let preview_font = (11.8 + ((font_size as f32 - 12.0) / 52.0) * 6.8).clamp(11.8, 18.6);
        let cap_pad_x = (6.0 + ((font_size as f32 - 12.0) / 52.0) * 4.0).clamp(6.0, 10.0);
        let cap_pad_y = (3.0 + ((font_size as f32 - 12.0) / 52.0) * 2.5).clamp(3.0, 5.5);

        let top_slots: &[(&str, &str)] = &[
            ("top_left", "左上角"),
            ("top_center", "顶部居中"),
            ("top_right", "右上角"),
        ];
        let bottom_slots: &[(&str, &str)] = &[
            ("bottom_left", "左下角"),
            ("bottom_center", "底部居中"),
            ("bottom_right", "右下角"),
        ];
        let all_positions: &[(&str, &str)] = &[
            ("top_left", "左上角"),
            ("top_center", "顶部居中"),
            ("top_right", "右上角"),
            ("bottom_left", "左下角"),
            ("bottom_center", "底部居中"),
            ("bottom_right", "右下角"),
        ];

        let cur_pos_label = all_positions
            .iter()
            .find(|(k, _)| *k == cur_pos.as_str())
            .map(|(_, l)| *l)
            .unwrap_or("底部居中");

        let build_live_capsule = || {
            h_flex()
                .flex_shrink_0()
                .px(px(9.0))
                .py(px(5.0))
                .gap(px(5.0))
                .items_center()
                .rounded(px(9.0))
                .bg(capsule_bg)
                .border_1()
                .border_color(hex_alpha(0xFFFFFF, 0x28))
                .shadow(floating_shadows(true))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .px(px(cap_pad_x))
                        .py(px(cap_pad_y))
                        .rounded(px(5.5))
                        .bg(mod_cap_bg)
                        .border_1()
                        .border_color(hex_alpha(mod_bg_hex, 0x88))
                        .child(
                            lucide_svg("key-win", (preview_font * 0.92).clamp(12.5, 17.5))
                                .text_color(mod_cap_fg),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px((preview_font * 0.80).max(11.8)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex_alpha(txt_hex, 0xA8))
                        .child("+"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(cap_pad_x))
                        .py(px(cap_pad_y))
                        .rounded(px(5.5))
                        .bg(hex_alpha(0xFFFFFF, 0x16))
                        .border_1()
                        .border_color(hex_alpha(0xFFFFFF, 0x26))
                        .text_size(px(preview_font))
                        .font_weight(FontWeight::BOLD)
                        .text_color(key_fg)
                        .child("E"),
                )
        };

        // 参照原 WebView2 KeycastPage 悬浮锚点美学：绝不把屏幕切分成 6 个大灰方格，
        // 而是保持桌面画布大片通透留白，6 方位仅在屏幕边缘呈现轻盈悬浮锚点，选中位直接展示实时按键胶囊
        let render_anchor = |slot_id: &'static str, slot_label: &'static str, cur: &str, cx: &mut Context<Self>| {
            let active = cur == slot_id;
            let align_h = if slot_id.ends_with("left") {
                "left"
            } else if slot_id.ends_with("right") {
                "right"
            } else {
                "center"
            };
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .when(align_h == "left", |d| d.justify_start())
                .when(align_h == "center", |d| d.justify_center())
                .when(align_h == "right", |d| d.justify_end())
                .items_center()
                .child(
                    div()
                        .id(SharedString::from(format!("kc-stage-slot-{slot_id}")))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.keycast_position = slot_id.to_string();
                            let dom = this.domains.entry("keycast".into()).or_insert_with(|| json!({}));
                            write_dotted_value(dom, "position", json!(slot_id));
                            this.invoke_host_action_and_refresh(
                                "keycast.updateSettings",
                                json!({ "position": slot_id }),
                                format!("已将按键回显位置切换至「{slot_label}」"),
                                "keycast",
                                cx,
                            );
                        }))
                        .child(if active {
                            div()
                                .p(px(2.5))
                                .rounded(px(11.5))
                                .bg(hex_alpha(accent_hex, if pal.dark { 0x26 } else { 0x16 }))
                                .border_1()
                                .border_color(pal.accent)
                                .child(build_live_capsule())
                                .into_any_element()
                        } else {
                            h_flex()
                                .px(px(9.0))
                                .py(px(4.0))
                                .gap(px(5.0))
                                .items_center()
                                .rounded(px(7.0))
                                .bg(if pal.dark {
                                    hsla(0.0, 0.0, 1.0, 0.06)
                                } else {
                                    hex_alpha(0xFFFFFF, 0xCC)
                                })
                                .border_1()
                                .border_color(if pal.dark {
                                    hsla(0.0, 0.0, 1.0, 0.16)
                                } else {
                                    hex_alpha(0x64748B, 0x42)
                                })
                                .hover(move |s| {
                                    s.bg(pal.accent_soft)
                                        .border_color(pal.accent)
                                })
                                .child(
                                    div()
                                        .size(px(5.0))
                                        .rounded(px(99.0))
                                        .bg(if pal.dark {
                                            hsla(0.0, 0.0, 1.0, 0.35)
                                        } else {
                                            hex_alpha(0x64748B, 0x66)
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if pal.dark {
                                            hsla(0.0, 0.0, 1.0, 0.72)
                                        } else {
                                            pal.text_secondary
                                        })
                                        .whitespace_nowrap()
                                        .child(slot_label),
                                )
                                .into_any_element()
                        }),
                )
        };

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            // 顶栏标题 + 桌面测试 + 恢复默认
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("按键回显 6 方位实时联动预览舞台"),
                            )
                            .child(
                                truncated_text_with_tooltip(
                                    "kc-stage-subtitle",
                                    "点击下方虚拟屏幕边缘 6 处悬浮锚点即刻切换定位；微预览胶囊实时同步字号、透明度、底色与智能对比度反色",
                                    12.0,
                                    FontWeight::MEDIUM,
                                    pal.text_muted,
                                )
                                .w_full(),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                std_button("kc-live-trigger", "立即桌面测试", BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .primary()
                                    .icon(t3k_btn_icon("play"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "keycast.trigger",
                                            json!({}),
                                            "已在桌面触发按键回显实时测试".into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("kc-reset-defaults", "恢复默认", BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "keycast.resetDefaults",
                                            json!({}),
                                            "已恢复按键回显默认外观与位置",
                                            "keycast",
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 真实物理比例阳极氧化铝合金显示器：通透干净桌面画布 + 6 处轻盈悬浮定位锚点
            .child({
                let (pw, ph) = crate::window_shell::primary_monitor_physical_resolution();
                let (mon_w, mon_h) = compute_monitor_mockup_size(pw, ph, 480.0, 276.0);
                let aspect = format_monitor_aspect_badge(pw, ph);
                let caption = Some(format!("主显示器比例 · {pw}×{ph} ({aspect})"));
                let screen_body = v_flex()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .p(px(12.0))
                    .justify_between()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_start()
                            .gap(px(8.0))
                            .children(top_slots.iter().map(|(sid, slbl)| {
                                render_anchor(sid, slbl, &cur_pos, cx)
                            })),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_end()
                            .gap(px(8.0))
                            .children(bottom_slots.iter().map(|(sid, slbl)| {
                                render_anchor(sid, slbl, &cur_pos, cx)
                            })),
                    );
                aluminum_monitor_mockup(mon_w, mon_h, caption, screen_body, pal)
            })
            // 实时视觉参数摘要（已移除冗余 6 方位重复芯片栏，直接点选上方虚拟显示器方位点切换）
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(6.0))
                    .flex_wrap()
                    .items_center()
                    .child(micro_tag(format!("位置：{cur_pos_label}"), true, pal))
                    .child(micro_tag(format!("字号：{font_size}px"), false, pal))
                    .child(micro_tag(format!("透明度：{opacity}%"), false, pal))
                    .child(micro_tag(
                        if mod_txt_auto {
                            "修饰键文字：智能高对比"
                        } else {
                            "修饰键文字：自定义"
                        },
                        false,
                        pal,
                    )),
            )
    }

    // ═════════════════════════════════════════════════════════════════════════
    // 9. 聚光灯与鼠标特效 (spotlight) — 3 形态 + 3 动效即时预览画廊 / 10 水波纹 + 9 流光卡片网格
    // ═════════════════════════════════════════════════════════════════════════
    pub(super) fn render_spotlight_workbench(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let sdom = self.domains.get("spotlight");
        let cur_mode = sdom
            .and_then(|v| v.get("doubleCtrlMode"))
            .and_then(Value::as_str)
            .unwrap_or("spotlight")
            .to_string();
        let cur_anim = sdom
            .and_then(|v| v.get("spotlightAnimStyle"))
            .and_then(Value::as_str)
            .unwrap_or("inward_gravity")
            .to_string();
        let ripple_enabled = sdom
            .and_then(|v| v.get("clickRippleEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cur_ripple = sdom
            .and_then(|v| v.get("clickRippleStyle"))
            .and_then(Value::as_str)
            .unwrap_or("sparkle_burst")
            .to_string();
        let trail_enabled = sdom
            .and_then(|v| v.get("mouseTrailEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cur_trail = sdom
            .and_then(|v| v.get("mouseTrailStyle"))
            .and_then(Value::as_str)
            .unwrap_or("sonar_pulses")
            .to_string();

        let mode_cards: &[(&str, &str, &str, &str)] = &[
            (
                "spotlight",
                "聚光灯暗角聚焦",
                "四周柔暗聚焦光标高亮圈，适合大屏汇报与教学指引",
                "sun",
            ),
            (
                "cinema_zoom",
                "电影级平滑放大",
                "无级硬件抗锯齿放大光标周边画面，支持滚轮微调倍率",
                "eye",
            ),
            (
                "cinema_zoom_ring",
                "放大镜 + 炫彩光环",
                "同步开启平滑画面放大与动态聚光光环，双重视觉突出",
                "sparkles",
            ),
        ];

        let anim_cards: &[(&str, &str, &str, &str)] = &[
            (
                "inward_gravity",
                "向心引力超聚焦",
                "外围光环疾速向光标中心坍缩锁定，聚焦感极强",
                "compass",
            ),
            (
                "tactical_sonar",
                "科技声纳探测",
                "多频脉冲声纳波纹精准扫描光标坐标位置",
                "scan-text",
            ),
            (
                "aurora_ripple",
                "极简极光涟漪",
                "柔和微晶渐变光环优雅呼吸扩散，演示无压迫感",
                "layers",
            ),
        ];

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            // 1. 顶部实时控制栏（立即体验 / 关闭预览 / 恢复默认）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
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
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("聚光灯与鼠标演示特效即时预览台"),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "spot-hero-sub",
                                            "局部最小包围盒渲染，彻底避让 Windows 专注助手免打扰；点击下方任意形态或动效卡立即在桌面预览",
                                            12.0,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("spot-trigger-now", "立即体验", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "spotlight.trigger",
                                                    json!({}),
                                                    "已立即在桌面唤起聚光灯效果".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("spot-dismiss-now", "关闭预览", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("x"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "spotlight.dismiss",
                                                    json!({}),
                                                    "已关闭聚光灯预览浮层".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("spot-reset-all", "恢复默认", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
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
                    ),
            )
            // 2. 视觉精选画廊 A：3 呼出形态 + 3 聚焦动效（点击即保存并自动桌面预览）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("呼出视觉形态与聚焦动效画廊（点选即实时预览）"),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child("点击下方卡片切换形态或聚焦动画后，将同步持久化配置并立即触发桌面真实效果"),
                            ),
                    )
                    // 3 张呼出形态卡
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .flex_wrap()
                            .children(mode_cards.iter().map(|(mid, title, desc, icon)| {
                                let active = cur_mode == *mid;
                                div()
                                    .id(SharedString::from(format!("spot-mode-card-{mid}")))
                                    .flex_1()
                                    .min_w(px(210.0))
                                    .p(px(12.0))
                                    .rounded(px(R_CARD))
                                    .cursor_pointer()
                                    .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                    .border(px(if active { 1.5 } else { 1.0 }))
                                    .border_color(if active { pal.accent } else { pal.border_hairline })
                                    .hover(move |s| s.border_color(pal.accent_border))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let dom = this
                                            .domains
                                            .entry("spotlight".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "doubleCtrlMode", json!(mid));
                                        this.invoke_host_action(
                                            "spotlight.updateSettings",
                                            json!({ "doubleCtrlMode": mid }),
                                            format!("已切换为「{title}」并触发实时预览"),
                                            cx,
                                        );
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "spotlight.trigger",
                                                json!({}),
                                            );
                                        }
                                    }))
                                    .child(
                                        v_flex()
                                            .gap(px(5.0))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        h_flex()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .child(
                                                                lucide_svg(icon, 15.0).text_color(if active {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_secondary
                                                                }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(if active {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(*title),
                                                            ),
                                                    )
                                                    .when(active, |r| {
                                                        r.child(
                                                            lucide_svg("check", 13.5)
                                                                .text_color(pal.accent_text),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(*desc),
                                            ),
                                    )
                            })),
                    )
                    .child(flat_divider(pal))
                    // 3 张聚焦动效卡
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .flex_wrap()
                            .children(anim_cards.iter().map(|(aid, title, desc, icon)| {
                                let active = cur_anim == *aid;
                                div()
                                    .id(SharedString::from(format!("spot-anim-card-{aid}")))
                                    .flex_1()
                                    .min_w(px(210.0))
                                    .p(px(11.0))
                                    .rounded(px(R_CARD))
                                    .cursor_pointer()
                                    .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                    .border(px(if active { 1.5 } else { 1.0 }))
                                    .border_color(if active { pal.accent } else { pal.border_hairline })
                                    .hover(move |s| s.border_color(pal.accent_border))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let dom = this
                                            .domains
                                            .entry("spotlight".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "spotlightAnimStyle", json!(aid));
                                        this.invoke_host_action(
                                            "spotlight.updateSettings",
                                            json!({ "spotlightAnimStyle": aid }),
                                            format!("已切换聚光灯动效为「{title}」并触发预览"),
                                            cx,
                                        );
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "spotlight.trigger",
                                                json!({}),
                                            );
                                        }
                                    }))
                                    .child(
                                        v_flex()
                                            .gap(px(4.0))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        h_flex()
                                                            .gap(px(6.0))
                                                            .items_center()
                                                            .child(
                                                                lucide_svg(icon, 14.0).text_color(if active {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_secondary
                                                                }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(if active {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(*title),
                                                            ),
                                                    )
                                                    .when(active, |r| {
                                                        r.child(
                                                            lucide_svg("check", 13.0)
                                                                .text_color(pal.accent_text),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(*desc),
                                            ),
                                    )
                            })),
                    ),
            )
            // 3. 10 款点击水波纹样式可视化卡片网格（开关关闭时默认折叠隐藏网格，开启瞬间展开）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("点击水波纹视觉样式库 (10 款 Direct2D 特效)"),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "spot-ripple-sub",
                                            if ripple_enabled {
                                                "支持左右中三键独立着色，点击下方任意卡片即刻切换样式"
                                            } else {
                                                "开启右侧开关后展开全部 10 款点击水波纹样式，支持左右中三键独立着色"
                                            },
                                            12.0,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(status_pill(
                                        if ripple_enabled { pal.success } else { pal.text_muted },
                                        if ripple_enabled { "水波纹已开启" } else { "水波纹未开启" },
                                        pal,
                                    ))
                                    .child(
                                        Switch::new("spot-quick-ripple-sw")
                                            .checked(ripple_enabled)
                                            .on_click(cx.listener(move |this, next: &bool, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("spotlight".into())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "clickRippleEnabled", json!(*next));
                                                this.invoke_host_action_and_refresh(
                                                    "spotlight.updateSettings",
                                                    json!({ "clickRippleEnabled": *next }),
                                                    if *next {
                                                        "已开启鼠标点击水波纹特效"
                                                    } else {
                                                        "已关闭鼠标点击水波纹特效"
                                                    },
                                                    "spotlight",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .when(ripple_enabled, |card| {
                        card.child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .flex_wrap()
                                .children(SPOTLIGHT_RIPPLE_GALLERY.iter().map(|(rid, title, desc, icon)| {
                                    let active = cur_ripple == *rid;
                                    div()
                                        .id(SharedString::from(format!("spot-ripple-card-{rid}")))
                                        .flex_1()
                                        .min_w(px(156.0))
                                        .p(px(10.0))
                                        .rounded(px(R_CONTROL))
                                        .cursor_pointer()
                                        .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                        .border(px(if active { 1.5 } else { 1.0 }))
                                        .border_color(if active { pal.accent } else { pal.border_hairline })
                                        .hover(move |s| s.border_color(pal.accent_border))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let dom = this
                                                .domains
                                                .entry("spotlight".into())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "clickRippleStyle", json!(rid));
                                            this.invoke_host_action(
                                                "spotlight.updateSettings",
                                                json!({ "clickRippleStyle": rid }),
                                                format!("已切换点击水波纹样式：{title}"),
                                                cx,
                                            );
                                        }))
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    h_flex()
                                                        .w_full()
                                                        .min_w_0()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(4.0))
                                                        .child(
                                                            h_flex()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .child(
                                                                    lucide_svg(icon, 13.5)
                                                                        .flex_shrink_0()
                                                                        .text_color(if active {
                                                                            pal.accent_text
                                                                        } else {
                                                                            pal.text_secondary
                                                                        }),
                                                                )
                                                                .child(
                                                                    truncated_text_with_tooltip(
                                                                        SharedString::from(format!("spot-ripple-ttl-{rid}")),
                                                                        *title,
                                                                        12.4,
                                                                        FontWeight::SEMIBOLD,
                                                                        if active {
                                                                            pal.accent_text
                                                                        } else {
                                                                            pal.text_primary
                                                                        },
                                                                    )
                                                                    .flex_1(),
                                                                ),
                                                        )
                                                        .when(active, |r| {
                                                            r.child(
                                                                lucide_svg("check", 12.5)
                                                                    .flex_shrink_0()
                                                                    .text_color(pal.accent_text),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(*desc),
                                                ),
                                        )
                                })),
                        )
                    }),
            )
            // 4. 9 款鼠标流光轨迹样式可视化卡片网格（开关关闭时默认折叠隐藏网格，开启瞬间展开）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("鼠标流光轨迹视觉样式库 (9 款高帧率尾迹)"),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "spot-trail-sub",
                                            if trail_enabled {
                                                "微视口局部追踪绘制，支持幻彩光谱或主题强调色自动适配"
                                            } else {
                                                "开启右侧开关后展开全部 9 款高帧率流光轨迹样式，零全屏开销"
                                            },
                                            12.0,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(status_pill(
                                        if trail_enabled { pal.success } else { pal.text_muted },
                                        if trail_enabled { "流光轨迹已开启" } else { "流光轨迹未开启" },
                                        pal,
                                    ))
                                    .child(
                                        Switch::new("spot-quick-trail-sw")
                                            .checked(trail_enabled)
                                            .on_click(cx.listener(move |this, next: &bool, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("spotlight".into())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "mouseTrailEnabled", json!(*next));
                                                this.invoke_host_action_and_refresh(
                                                    "spotlight.updateSettings",
                                                    json!({ "mouseTrailEnabled": *next }),
                                                    if *next {
                                                        "已开启鼠标移动流光轨迹"
                                                    } else {
                                                        "已关闭鼠标移动流光轨迹"
                                                    },
                                                    "spotlight",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .when(trail_enabled, |card| {
                        card.child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .flex_wrap()
                                .children(SPOTLIGHT_TRAIL_GALLERY.iter().map(|(tid, title, desc, icon)| {
                                    let active = cur_trail == *tid;
                                    div()
                                        .id(SharedString::from(format!("spot-trail-card-{tid}")))
                                        .flex_1()
                                        .min_w(px(156.0))
                                        .p(px(10.0))
                                        .rounded(px(R_CONTROL))
                                        .cursor_pointer()
                                        .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                        .border(px(if active { 1.5 } else { 1.0 }))
                                        .border_color(if active { pal.accent } else { pal.border_hairline })
                                        .hover(move |s| s.border_color(pal.accent_border))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let dom = this
                                                .domains
                                                .entry("spotlight".into())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "mouseTrailStyle", json!(tid));
                                            this.invoke_host_action(
                                                "spotlight.updateSettings",
                                                json!({ "mouseTrailStyle": tid }),
                                                format!("已切换鼠标流光轨迹样式：{title}"),
                                                cx,
                                            );
                                        }))
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    h_flex()
                                                        .w_full()
                                                        .min_w_0()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(4.0))
                                                        .child(
                                                            h_flex()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .child(
                                                                    lucide_svg(icon, 13.5)
                                                                        .flex_shrink_0()
                                                                        .text_color(if active {
                                                                            pal.accent_text
                                                                        } else {
                                                                            pal.text_secondary
                                                                        }),
                                                                )
                                                                .child(
                                                                    truncated_text_with_tooltip(
                                                                        SharedString::from(format!("spot-trail-ttl-{tid}")),
                                                                        *title,
                                                                        12.4,
                                                                        FontWeight::SEMIBOLD,
                                                                        if active {
                                                                            pal.accent_text
                                                                        } else {
                                                                            pal.text_primary
                                                                        },
                                                                    )
                                                                    .flex_1(),
                                                                ),
                                                        )
                                                        .when(active, |r| {
                                                            r.child(
                                                                lucide_svg("check", 12.5)
                                                                    .flex_shrink_0()
                                                                    .text_color(pal.accent_text),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(*desc),
                                                ),
                                        )
                                })),
                        )
                    }),
            )
    }

    // ═════════════════════════════════════════════════════════════════════════
    // 10. 远程控制增强 (remote_boost) — 双采准星 / 内置 28 项折叠胶囊 / 3 处二次确认 / 克制中文态
    // ═════════════════════════════════════════════════════════════════════════
    pub(super) fn render_remote_boost_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let cls_inp = self.get_or_create_input(
            "rem-cls-input",
            "输入受管远程窗口类名（如 TSSHELLWND / RustDesk / ToDesk_Remote）...",
            window,
            cx,
        );
        let cls_inp_for_add = cls_inp.clone();

        let rdom = self.domains.get("remote");
        let is_remote_fg = self
            .remote_state
            .get("isRemoteForeground")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let active_proc = self
            .remote_state
            .get("activeProcess")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let ime_sanitized = self
            .remote_state
            .get("imeSanitized")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let tunnel_enabled = rdom
            .and_then(|v| v.get("hotkeyTunnelEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        // 读取 targetProcesses（若为空则兜底 18 项常见远控客户端）
        let raw_procs: Vec<String> = rdom
            .and_then(|v| v.get("targetProcesses"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let procs_using_default = raw_procs.is_empty();
        let target_procs: Vec<String> = if procs_using_default {
            DEFAULT_REMOTE_PROCESSES.iter().map(|s| (*s).to_string()).collect()
        } else {
            raw_procs
        };

        // 读取 targetClasses（若为空则兜底 10 项默认受管远程窗口类名）
        let raw_classes: Vec<String> = rdom
            .and_then(|v| v.get("targetClasses"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let classes_using_default = raw_classes.is_empty();
        let target_classes: Vec<String> = if classes_using_default {
            DEFAULT_REMOTE_CLASSES.iter().map(|s| (*s).to_string()).collect()
        } else {
            raw_classes
        };

        // 将受管名单拆分为「内置默认」与「用户自定义」：28 款内置项默认折叠，自定义项始终直显
        let mut builtin_procs: Vec<String> = Vec::new();
        let mut custom_procs: Vec<String> = Vec::new();
        for p in &target_procs {
            if DEFAULT_REMOTE_PROCESSES.iter().any(|d| d.eq_ignore_ascii_case(p)) {
                builtin_procs.push(p.clone());
            } else {
                custom_procs.push(p.clone());
            }
        }
        let mut builtin_classes: Vec<String> = Vec::new();
        let mut custom_classes: Vec<String> = Vec::new();
        for c in &target_classes {
            if DEFAULT_REMOTE_CLASSES.iter().any(|d| d.eq_ignore_ascii_case(c)) {
                builtin_classes.push(c.clone());
            } else {
                custom_classes.push(c.clone());
            }
        }
        let builtin_total = builtin_procs.len() + builtin_classes.len();
        let builtin_expanded = *self.ui_flags.get("rem_builtin_expanded").unwrap_or(&false);

        let procs_for_add = target_procs.clone();
        let procs_for_del_builtin = target_procs.clone();
        let procs_for_del_custom = target_procs.clone();
        let classes_for_add = target_classes.clone();
        let classes_for_del_builtin = target_classes.clone();
        let classes_for_del_custom = target_classes.clone();

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            // 1. 远控实时会话护航状态卡（克制清晰中文状态 + 7 透传系统热键徽标 + 一键卡键急救 + 二次确认恢复默认）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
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
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("远程桌面会话实时护航状态"),
                                            )
                                            .child(if is_remote_fg {
                                                pulsing_status_pill(
                                                    "rem-fg-active",
                                                    pal.success,
                                                    if active_proc.is_empty() {
                                                        "远控会话护航中".to_string()
                                                    } else {
                                                        format!("远控会话护航中 · {active_proc}")
                                                    },
                                                    pal,
                                                )
                                            } else {
                                                calm_dot_badge(
                                                    "未检测到远控前台 · 静默待机",
                                                    pal.text_muted,
                                                    pal,
                                                )
                                            })
                                            .when(ime_sanitized, |r| {
                                                r.child(calm_dot_badge(
                                                    "本地输入法已切纯英文",
                                                    pal.accent,
                                                    pal,
                                                ))
                                            }),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "rem-session-desc",
                                            if ime_sanitized {
                                                "当前已自动切换本机为纯英文键盘布局，防止本机中文输入法抢夺远端快捷键与键位"
                                            } else {
                                                "切入任意受管远控窗口后将自动激活热键直通隧道，并在切回本地时自动净化输入法状态"
                                            },
                                            12.0,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("rem-emergency-flush", "一键释放卡键急救", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("zap"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "remote.emergencyFlush",
                                                    json!({}),
                                                    "已执行一键卡键冲刷，所有卡死修饰键与输入法状态已释放",
                                                    "remote_boost",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("rem-refresh-state", "刷新状态", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("refresh-cw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fetch_domain_for_page("remote_boost", cx);
                                                this.toast_text = Some(("已刷新远程会话实时状态".into(), false));
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        std_button("rem-reset-defaults", "恢复默认", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_confirm_modal(
                                                    "确认恢复远程控制默认配置",
                                                    "将把远程控制增强的所有开关、热键以及客户端进程/窗口类名名单全部恢复为出厂默认值，自定义名单将被清空。确定继续？",
                                                    "确认恢复默认",
                                                    true,
                                                    "remote.resetDefaults",
                                                    json!({}),
                                                    "已恢复远程控制增强默认名单与参数",
                                                    "remote_boost",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 7 枚系统热键透传可视化徽标
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("远控直通透传系统热键清单 (7 项)"),
                                    )
                                    .child(micro_tag(
                                        if tunnel_enabled {
                                            "隧道已启用 · 直达远端"
                                        } else {
                                            "隧道已暂停"
                                        },
                                        tunnel_enabled,
                                        pal,
                                    )),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .children(REMOTE_TUNNEL_HOTKEYS.iter().map(|(hk, desc)| {
                                        h_flex()
                                            .px(px(9.0))
                                            .py(px(5.0))
                                            .gap(px(6.0))
                                            .items_center()
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(if tunnel_enabled {
                                                pal.border_subtle
                                            } else {
                                                pal.border_hairline
                                            })
                                            .child(kbd_combo(hk, pal))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(*desc),
                                            )
                                    })),
                            ),
                    ),
            )
            // 2. 屏幕准星双采远控窗口 + 内置 28 款支持清单可展开折叠胶囊
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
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
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("远控目标快速采集与内置支持清单"),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "rem-dual-pick-desc",
                                            "使用屏幕准星点击任意远控画布窗口，一次性双采进程名与 Win32 窗口类名并自动写入受管白名单",
                                            12.0,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        std_button("rem-dual-screen-pick", "屏幕准星双采远控窗口", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("crosshair"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.start_native_screen_window_pick("remote_dual", cx);
                                            })),
                                    )
                                    .child(
                                        std_button("rem-winpicker-proc", "从运行窗口选择进程", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("app-window"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_window_picker_modal(
                                                    "remote_proc",
                                                    "选择远控客户端进程",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    // 高雅可展开折叠胶囊：默认折叠 28 项内置进程与窗口类名，彻底消除芯片瀑布轰炸
                    .child(
                        h_flex()
                            .id("rem-builtin-toggle-capsule")
                            .w_full()
                            .min_w_0()
                            .px(px(12.0))
                            .py(px(9.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(if builtin_expanded {
                                pal.accent_border
                            } else {
                                pal.border_hairline
                            })
                            .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                            .cursor_pointer()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui_flags
                                    .insert("rem_builtin_expanded".into(), !builtin_expanded);
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("shield", 14.0)
                                            .flex_shrink_0()
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "rem-builtin-capsule-lbl",
                                            format!(
                                                "内置支持 {} 款远控客户端与窗口类名 · {}",
                                                builtin_total,
                                                if builtin_expanded {
                                                    "点击收起明细"
                                                } else {
                                                    "点击查看明细"
                                                }
                                            ),
                                            12.4,
                                            FontWeight::SEMIBOLD,
                                            pal.text_primary,
                                        )
                                        .flex_1(),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(micro_tag(
                                        format!("{} 进程 / {} 类名", builtin_procs.len(), builtin_classes.len()),
                                        false,
                                        pal,
                                    ))
                                    .child(
                                        lucide_svg(
                                            if builtin_expanded {
                                                "chevron-up"
                                            } else {
                                                "chevron-down"
                                            },
                                            14.0,
                                        )
                                        .flex_shrink_0()
                                        .text_color(pal.text_muted),
                                    ),
                            ),
                    )
                    .when(builtin_expanded, |card| {
                        card.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(12.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(format!("内置远控客户端进程 ({})", builtin_procs.len())),
                                        )
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(builtin_procs.into_iter().enumerate().map(|(i, proc_name)| {
                                                    let p_rm = proc_name.clone();
                                                    let list_now = procs_for_del_builtin.clone();
                                                    h_flex()
                                                        .max_w(px(260.0))
                                                        .min_w_0()
                                                        .pl(px(9.0))
                                                        .pr(px(4.0))
                                                        .h(px(28.0))
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .rounded(px(R_CONTROL))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .child(
                                                            lucide_svg("monitor", 12.5)
                                                                .flex_shrink_0()
                                                                .text_color(pal.text_muted),
                                                        )
                                                        .child(truncated_text_with_tooltip(
                                                            SharedString::from(format!("rem-bproc-lbl-{i}")),
                                                            proc_name,
                                                            12.0,
                                                            FontWeight::MEDIUM,
                                                            pal.text_primary,
                                                        ))
                                                        .child(
                                                            icon_button(
                                                                SharedString::from(format!("rem-bproc-del-{i}")),
                                                                "x",
                                                                "移出受管进程名单",
                                                                20.0,
                                                            )
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let mut next = list_now.clone();
                                                                next.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                                                let dom = this
                                                                    .domains
                                                                    .entry("remote".into())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(dom, "targetProcesses", json!(next));
                                                                this.invoke_host_action_and_refresh(
                                                                    "remote.updateSettings",
                                                                    json!({ "targetProcesses": next }),
                                                                    format!("已移除远控进程：{p_rm}"),
                                                                    "remote_boost",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                })),
                                        ),
                                )
                                .child(flat_divider(pal))
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(format!("内置远控窗口类名 ({})", builtin_classes.len())),
                                        )
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .children(builtin_classes.into_iter().enumerate().map(|(i, cls_name)| {
                                                    let c_rm = cls_name.clone();
                                                    let list_now = classes_for_del_builtin.clone();
                                                    h_flex()
                                                        .max_w(px(260.0))
                                                        .min_w_0()
                                                        .pl(px(6.0))
                                                        .pr(px(4.0))
                                                        .h(px(28.0))
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .rounded(px(R_CONTROL))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                SharedString::from(format!("rem-bcls-lbl-{i}")),
                                                                cls_name,
                                                                11.8,
                                                                FontWeight::MEDIUM,
                                                                pal.text_primary,
                                                            )
                                                            .px(px(6.0))
                                                            .py(px(1.5))
                                                            .rounded(px(R_CHIP))
                                                            .bg(pal.control_track)
                                                            .font_family(cached_mono_font_family()),
                                                        )
                                                        .child(
                                                            icon_button(
                                                                SharedString::from(format!("rem-bcls-del-{i}")),
                                                                "x",
                                                                "移除此窗口类名",
                                                                20.0,
                                                            )
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let mut next = list_now.clone();
                                                                next.retain(|x| !x.eq_ignore_ascii_case(&c_rm));
                                                                let dom = this
                                                                    .domains
                                                                    .entry("remote".into())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(dom, "targetClasses", json!(next));
                                                                this.invoke_host_action_and_refresh(
                                                                    "remote.updateSettings",
                                                                    json!({ "targetClasses": next }),
                                                                    format!("已移除受管窗口类名：{c_rm}"),
                                                                    "remote_boost",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                })),
                                        ),
                                ),
                        )
                    }),
            )
            // 3. 用户自定义远控客户端进程白名单（始终直显 + 自动补全 .exe + 二次确认恢复默认）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(format!(
                                                        "自定义远控客户端进程 ({})",
                                                        custom_procs.len()
                                                    )),
                                            )
                                            .child(micro_tag(
                                                format!("总生效 {} 项", target_procs.len()),
                                                false,
                                                pal,
                                            )),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "rem-proc-sub",
                                            "在此追加额外远控软件进程（自动补全 .exe 后缀，如 moonlight -> moonlight.exe）",
                                            12.0,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    ),
                            )
                            .child(
                                std_button("rem-reset-procs", "恢复 18 项默认进程", BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let defs: Vec<String> = DEFAULT_REMOTE_PROCESSES
                                            .iter()
                                            .map(|s| (*s).to_string())
                                            .collect();
                                        this.open_confirm_modal(
                                            "确认恢复默认远控进程名单",
                                            "将把受管远控客户端进程重置为内置 18 款默认名单，您手动添加的自定义进程将被移除。确定继续？",
                                            "确认恢复",
                                            true,
                                            "remote.updateSettings",
                                            json!({ "targetProcesses": defs }),
                                            "已恢复 18 项默认远控客户端进程名单",
                                            "remote_boost",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row().items_center())
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::RemoteProc)).cleanable(true)),
                            )
                            .child(
                                std_button("rem-add-proc", "添加远控进程", BTN_H_STANDARD)
                                    .flex_shrink_0()
                                    .primary()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let norm = normalize_remote_process_name(
                                            &this.lazy_input(super::LazyInputSlot::RemoteProc).read(cx).value(),
                                        );
                                        if norm.is_empty() {
                                            this.toast_text = Some((
                                                "请输入远控客户端进程名（如 moonlight 或 RustDesk.exe）".into(),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let mut next = procs_for_add.clone();
                                        if next.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                                            this.toast_text =
                                                Some((format!("进程 {norm} 已在受管名单中"), false));
                                            cx.notify();
                                            return;
                                        }
                                        next.push(norm.clone());
                                        this.lazy_input(super::LazyInputSlot::RemoteProc)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        let dom = this
                                            .domains
                                            .entry("remote".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "targetProcesses", json!(next));
                                        this.invoke_host_action_and_refresh(
                                            "remote.updateSettings",
                                            json!({ "targetProcesses": next }),
                                            format!("已添加远控进程：{norm}"),
                                            "remote_boost",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .when(!custom_procs.is_empty(), |card| {
                        card.child(flat_divider(pal)).child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(7.0))
                                .flex_wrap()
                                .children(custom_procs.into_iter().enumerate().map(|(i, proc_name)| {
                                    let p_rm = proc_name.clone();
                                    let list_now = procs_for_del_custom.clone();
                                    h_flex()
                                        .max_w(px(280.0))
                                        .min_w_0()
                                        .pl(px(9.0))
                                        .pr(px(4.0))
                                        .h(px(28.0))
                                        .gap(px(5.0))
                                        .items_center()
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent_border)
                                        .child(
                                            lucide_svg("monitor", 12.5)
                                                .flex_shrink_0()
                                                .text_color(pal.accent_text),
                                        )
                                        .child(truncated_text_with_tooltip(
                                            SharedString::from(format!("rem-cproc-lbl-{i}")),
                                            proc_name,
                                            12.2,
                                            FontWeight::SEMIBOLD,
                                            pal.accent_text,
                                        ))
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("rem-proc-del-{i}")),
                                                "x",
                                                "移除此自定义进程",
                                                20.0,
                                            )
                                            .flex_shrink_0()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = list_now.clone();
                                                next.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                                let dom = this
                                                    .domains
                                                    .entry("remote".into())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "targetProcesses", json!(next));
                                                this.invoke_host_action_and_refresh(
                                                    "remote.updateSettings",
                                                    json!({ "targetProcesses": next }),
                                                    format!("已移除远控进程：{p_rm}"),
                                                    "remote_boost",
                                                    cx,
                                                );
                                            })),
                                        )
                                })),
                        )
                    }),
            )
            // 4. 用户自定义受管远程窗口类名白名单（始终直显 + 11.8px 等宽徽章 + 二次确认恢复默认）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(format!(
                                                        "自定义远控窗口类名 ({})",
                                                        custom_classes.len()
                                                    )),
                                            )
                                            .child(micro_tag(
                                                format!("总生效 {} 项", target_classes.len()),
                                                false,
                                                pal,
                                            )),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "rem-cls-sub",
                                            "通过 Win32 窗口类名精确识别远控画布窗口，避免误伤普通设置页；推荐使用上方「屏幕准星双采」自动填入",
                                            12.0,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    ),
                            )
                            .child(
                                std_button("rem-reset-classes", "恢复 10 项默认类名", BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let defs: Vec<String> = DEFAULT_REMOTE_CLASSES
                                            .iter()
                                            .map(|s| (*s).to_string())
                                            .collect();
                                        this.open_confirm_modal(
                                            "确认恢复默认远控窗口类名",
                                            "将把受管远程窗口类名重置为内置 10 项默认列表，您手动添加的自定义类名将被移除。确定继续？",
                                            "确认恢复",
                                            true,
                                            "remote.updateSettings",
                                            json!({ "targetClasses": defs }),
                                            "已恢复 10 项默认远程窗口类名",
                                            "remote_boost",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row().items_center())
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&cls_inp).cleanable(true)),
                            )
                            .child(
                                std_button("rem-add-cls", "添加窗口类名", BTN_H_STANDARD)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let raw_c = cls_inp_for_add.read(cx).value().trim().to_string();
                                        if raw_c.is_empty() {
                                            this.toast_text = Some((
                                                "请输入要添加的 Win32 窗口类名（如 TSSHELLWND）".into(),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let mut next = classes_for_add.clone();
                                        if next.iter().any(|x| x.eq_ignore_ascii_case(&raw_c)) {
                                            this.toast_text =
                                                Some((format!("窗口类名 {raw_c} 已存在"), false));
                                            cx.notify();
                                            return;
                                        }
                                        next.push(raw_c.clone());
                                        cls_inp_for_add
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        let dom = this
                                            .domains
                                            .entry("remote".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "targetClasses", json!(next));
                                        this.invoke_host_action_and_refresh(
                                            "remote.updateSettings",
                                            json!({ "targetClasses": next }),
                                            format!("已添加受管窗口类名：{raw_c}"),
                                            "remote_boost",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .when(!custom_classes.is_empty(), |card| {
                        card.child(flat_divider(pal)).child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(7.0))
                                .flex_wrap()
                                .children(custom_classes.into_iter().enumerate().map(|(i, cls_name)| {
                                    let c_rm = cls_name.clone();
                                    let list_now = classes_for_del_custom.clone();
                                    h_flex()
                                        .max_w(px(280.0))
                                        .min_w_0()
                                        .pl(px(6.0))
                                        .pr(px(4.0))
                                        .h(px(28.0))
                                        .gap(px(5.0))
                                        .items_center()
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent_border)
                                        .child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!("rem-ccls-lbl-{i}")),
                                                cls_name,
                                                11.8,
                                                FontWeight::SEMIBOLD,
                                                pal.accent_text,
                                            )
                                            .px(px(6.0))
                                            .py(px(1.5))
                                            .rounded(px(R_CHIP))
                                            .bg(pal.surface_bg)
                                            .font_family(cached_mono_font_family()),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("rem-cls-del-{i}")),
                                                "x",
                                                "移除此自定义窗口类名",
                                                20.0,
                                            )
                                            .flex_shrink_0()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = list_now.clone();
                                                next.retain(|x| !x.eq_ignore_ascii_case(&c_rm));
                                                let dom = this
                                                    .domains
                                                    .entry("remote".into())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "targetClasses", json!(next));
                                                this.invoke_host_action_and_refresh(
                                                    "remote.updateSettings",
                                                    json!({ "targetClasses": next }),
                                                    format!("已移除受管窗口类名：{c_rm}"),
                                                    "remote_boost",
                                                    cx,
                                                );
                                            })),
                                        )
                                })),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod control_page_tests {
    use super::*;

    #[test]
    fn snap_layout_friendly_names_map_builtin_english_and_preserve_custom() {
        assert_eq!(friendly_snap_layout_name("Priority Grid", 3), "主次三栏");
        assert_eq!(friendly_snap_layout_name("Columns", 2), "左右双列");
        assert_eq!(friendly_snap_layout_name("Columns", 3), "等宽三列");
        assert_eq!(friendly_snap_layout_name("Rows", 2), "上下横排");
        assert_eq!(friendly_snap_layout_name("Grid", 4), "均匀网格");
        assert_eq!(friendly_snap_layout_name("Focus", 3), "聚焦居中");
        assert_eq!(friendly_snap_layout_name("我的代码布局", 2), "我的代码布局");
    }

    #[test]
    fn wm_scope_summary_never_leaks_raw_hardware_display_guid() {
        let monitors = vec![json!({
            "id": "DISPLAY#SDC414D#4&37B76432&0&UID8388688#{E6F07B5F-EE97-4A90-B076-33F57BF4EAA7}",
            "name": "Display 1",
            "width": 3456,
            "height": 2160,
            "isPrimary": true,
        })];
        let vdesktops = vec![json!({
            "id": "{GUID-DESKTOP-01}",
            "name": "常规",
            "isCurrent": true,
        })];

        let summary = friendly_wm_scope_summary(
            &monitors,
            "DISPLAY#SDC414D#4&37B76432&0&UID8388688#{E6F07B5F-EE97-4A90-B076-33F57BF4EAA7}",
            &vdesktops,
            "{GUID-DESKTOP-01}",
            true,
        );
        assert!(summary.contains("Display 1"));
        assert!(summary.contains("主屏"));
        assert!(summary.contains("3456×2160"));
        assert!(summary.contains("常规"));
        assert!(!summary.contains("DISPLAY#"));
        assert!(!summary.contains("UID"));
        assert!(!summary.contains("E6F07B5F"));
        assert!(!summary.contains("{GUID"));
    }

    #[test]
    fn gesture_builtin_action_summary_hides_internal_numeric_command_ids() {
        let domains = std::collections::HashMap::new();
        let action = json!({
            "type": 2,
            "name": "上一个虚拟桌面",
            "builtinCmd": 25,
        });
        let (name, badge, detail) = format_gesture_action_summary(&action, &domains);
        assert_eq!(name, "上一个虚拟桌面");
        assert_eq!(badge, "内置命令");
        assert!(!detail.contains("#25"), "detail should not expose internal numeric ID: {detail}");
    }

    #[test]
    fn gesture_none_action_summary_renders_neutral_disable_badge() {
        let domains = std::collections::HashMap::new();
        let unnamed = json!({
            "type": 5,
            "name": "",
        });
        let (name, badge, detail) = format_gesture_action_summary(&unnamed, &domains);
        assert_eq!(name, "已禁用 · 屏蔽全局");
        assert_eq!(badge, "已禁用 · 屏蔽全局");
        assert!(detail.is_empty());

        let named = json!({
            "type": 5,
            "name": "禁用此手势",
        });
        let (name2, badge2, detail2) = format_gesture_action_summary(&named, &domains);
        assert_eq!(name2, "禁用此手势");
        assert_eq!(badge2, "已禁用 · 屏蔽全局");
        assert!(detail2.is_empty());
    }

    #[test]
    fn gesture_prefix_conflict_only_warns_when_shorter_stroke_uses_instant_execute() {
        let mappings = vec![
            json!({
                "enabled": true,
                "instantExecute": false,
                "gestureCode": "D",
                "action": { "type": 2, "name": "最小化", "builtinCmd": 3 }
            }),
            json!({
                "enabled": true,
                "instantExecute": false,
                "gestureCode": "D-R",
                "action": { "type": 0, "name": "关闭标签页", "keyStroke": "Ctrl+W" }
            }),
            json!({
                "enabled": true,
                "instantExecute": false,
                "gestureCode": "D-R-D",
                "action": { "type": 2, "name": "屏幕截图", "builtinCmd": 10 }
            }),
        ];

        // 双方都未开启即时触发时，编辑 D-R 不得误报前缀冲突
        let (exact, prefixes) = detect_gesture_conflicts("D-R", &mappings, Some(1), false);
        assert!(exact.is_none());
        assert!(prefixes.is_empty(), "non-instant coexistence must not warn: {prefixes:?}");

        // 若当前编辑的短轨迹 D-R 开启了即时触发，则会抢占更长的 D-R-D，必须精准提示
        let (_, prefixes_when_editing_instant) =
            detect_gesture_conflicts("D-R", &mappings, Some(1), true);
        assert_eq!(prefixes_when_editing_instant.len(), 1);
        assert!(prefixes_when_editing_instant[0].contains("屏幕截图"));

        // 若更短的 D 开启了即时触发，编辑 D-R 时必须精准提示 D 会抢占
        let mut instant_short = mappings.clone();
        instant_short[0]["instantExecute"] = json!(true);
        let (_, prefixes_when_other_instant) =
            detect_gesture_conflicts("D-R", &instant_short, Some(1), false);
        assert_eq!(prefixes_when_other_instant.len(), 1);
        assert!(prefixes_when_other_instant[0].contains("最小化"));

        // 精确重复轨迹无论是否即时触发都必须报红
        let (exact_dup, _) = detect_gesture_conflicts("D-R", &mappings, None, false);
        assert_eq!(exact_dup.as_deref(), Some("关闭标签页"));
    }

    #[test]
    fn builtin_command_picker_count_and_semantic_icons_are_accurate_and_embedded() {
        use gpui_kit::AssetSource as _;
        use crate::assets_icons::{t3k_icon_path, Tools3000Assets};

        let active_cmds = filter_builtin_commands("", None);
        assert_eq!(
            SettingsAppView::active_builtin_command_count(),
            active_cmds.len(),
            "active builtin command count must match non-deprecated filtered commands"
        );
        assert_eq!(active_cmds.len(), 49);

        // 锁定屏幕、区域截图、切换虚拟桌面等高频内置功能必须使用语义图标而非硬编码闪电 zap
        assert_eq!(SettingsAppView::builtin_command_icon(8), "lock");
        assert_eq!(SettingsAppView::builtin_command_icon(10), "camera");
        assert_eq!(SettingsAppView::builtin_command_icon(24), "volume-x");

        let mut distinct_icons = std::collections::HashSet::new();
        for cmd in &active_cmds {
            let icon = SettingsAppView::builtin_command_icon(cmd.index);
            assert!(
                icon != "zap",
                "builtin command #{} ({}) must not fall back to misleading generic zap icon",
                cmd.index,
                cmd.label_zh
            );
            distinct_icons.insert(icon);
            let path = t3k_icon_path(icon);
            let loaded = Tools3000Assets.load(path.as_ref()).expect("asset load ok");
            assert!(
                loaded.is_some(),
                "builtin command #{} icon '{}' ({}) missing from Tools3000Assets",
                cmd.index,
                icon,
                path
            );
        }
        assert!(distinct_icons.len() >= 15, "expected rich semantic icon diversity");
    }

    #[test]
    fn running_window_filter_excludes_all_tools3000_suite_processes() {
        let open_windows = vec![
            json!({ "processName": "Tools3000.exe", "title": "Tools3000" }),
            json!({ "processName": "Tools3000_GpuiHost.exe", "title": "Tools3000 设置" }),
            json!({ "processName": "tools3000_windowkit.exe", "title": "WindowKit" }),
            json!({ "processName": "Tools3000_Todo.exe", "title": "To Do" }),
            json!({ "processName": "Tools3000_Viewer.exe", "title": "QuickLook" }),
            json!({ "processName": "chrome.exe", "title": "GitHub - Google Chrome" }),
            json!({ "processName": "Code.exe", "title": "settings.rs - Tools3000 - Visual Studio Code" }),
        ];
        let filtered = unique_running_processes(&open_windows);
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].0, "chrome.exe");
        assert_eq!(filtered[1].0, "code.exe");
        assert!(super::super::settings_modals::is_tools3000_suite_process("C:\\Program Files\\Tools3000\\Tools3000_GpuiHost.exe"));
        assert!(!super::super::settings_modals::is_tools3000_suite_process("chrome.exe"));
    }

    #[test]
    fn friendly_app_label_prefers_human_readable_names_over_raw_exe() {
        use super::super::settings_modals::friendly_app_label_for_window;
        assert_eq!(friendly_app_label_for_window("chrome.exe", "Any Tab - Google Chrome"), "Chrome");
        assert_eq!(friendly_app_label_for_window("Code.exe", "main.rs - VS Code"), "VS Code");
        assert_eq!(friendly_app_label_for_window("explorer.exe", "下载"), "文件资源管理器");
        assert_eq!(friendly_app_label_for_window("typora.exe", "README.md - Typora"), "Typora");
        assert_eq!(friendly_app_label_for_window("argus-admin.exe", ""), "Argus-admin");
    }
}
