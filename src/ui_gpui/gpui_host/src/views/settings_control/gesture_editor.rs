// ─────────────────────────────────────────────────────────────────────────────
// settings_control/gesture_editor.rs — 鼠标手势新建/编辑单焦点因果流悬浮模态窗
//
// 架构准则（Apple Shortcuts × Linear × Raycast 风格低认知负荷单焦点因果流）：
//   1. 单列清爽居中弹窗 min(92vw, 680px) + 唯一顺滑垂直滚轴，彻底消除双滚轴打架与顶栏裁切；
//   2. 焦点 ①「1. 手势触发」英雄卡片：4 段模式切换（画轨迹/双键摇杆/几何图形/手动微调），
//      编辑已有规则自动归位对应模式，无方向轨迹时 100% 隐藏末端修饰键噪音；
//   3. 焦点 ②「2. 执行动作」极简动作区：单行 7 类紧凑图标标签栏 + 默认收起的 Command-K
//      2 列宽卡内置功能选择器（点选即自动收起并智能回填显示名）；
//   4. 焦点 ③「名称、备注与高级选项」默认静默单行折叠，自动回显摘要，100% 保留全量高级能力。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::{Entity, Hsla};

use super::*;
use crate::typography::{fpx, spx, LH_CAPTION, TYPE_BODY, TYPE_CAPTION, TYPE_SUBHEAD};

#[path = "gesture_action_panels.rs"]
mod action_panels;

/// 内置功能选择器默认折叠状态（首屏仅呈现 1 行已选功能槽）
pub(super) const DEFAULT_BUILTIN_PICKER_OPEN: bool = false;
/// 名称、备注与高级选项默认折叠状态
pub(super) const DEFAULT_META_ADV_OPEN: bool = false;
/// 轨迹末端修饰键展开条默认折叠状态
pub(super) const DEFAULT_SUFFIX_BAR_OPEN: bool = false;
/// 手动微调模式下的常用边缘预设与原始编码区默认折叠状态（首屏防按钮轰炸）
pub(super) const DEFAULT_MANUAL_EXTRAS_OPEN: bool = false;

/// #59 一步框选 OCR 并静默复制到剪贴板补充规格（兼容 catalog 同步前平滑展示，同步后自动去重）
const EXTRA_BUILTIN_CMD_OCR_SILENT_COPY: tools3000_settings_model::BuiltinCmdSpec =
    tools3000_settings_model::BuiltinCmdSpec {
        index: 59,
        group: BuiltinCmdGroup::Tools,
        label_zh: "",
        label_en: "One-Step Region OCR & Copy",
        keywords: "ocr copy clipboard silent capture region shizi fuzhi yibukuangxuan jianqieban",
        deprecated: false,
    };

/// 手势触发英雄卡片 4 段模式切换（画轨迹 / 双键摇杆 / 几何图形 / 手动微调）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GestureTriggerMode {
    Draw,
    Rocker,
    Shape,
    Manual,
}

impl GestureTriggerMode {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Draw => "draw",
            Self::Rocker => "rocker",
            Self::Shape => "shape",
            Self::Manual => "manual",
        }
    }

    pub(super) fn from_str_or_code(stored: Option<&str>, code: &str) -> Self {
        match stored.map(str::trim) {
            Some("draw") => Self::Draw,
            Some("rocker") => Self::Rocker,
            Some("shape") => Self::Shape,
            Some("manual") => Self::Manual,
            _ => detect_trigger_mode_from_code(code),
        }
    }
}

/// 根据手势编码智能推导默认触发模式：摇杆 -> `Rocker`；几何图形 -> `Shape`；其余 -> `Draw`
pub(super) fn detect_trigger_mode_from_code(code: &str) -> GestureTriggerMode {
    if is_rocker_gesture_code(code) {
        GestureTriggerMode::Rocker
    } else if is_shape_gesture_code(code) {
        GestureTriggerMode::Shape
    } else {
        GestureTriggerMode::Draw
    }
}

/// 计算单列居中手势编辑弹窗尺寸：默认严格 `min(92vw, 680px)`，展开态适度放宽且永不双列分栏
pub(super) fn resolve_gesture_editor_modal_bounds(
    vp_w: f32,
    vp_h: f32,
    expanded: bool,
) -> (f32, f32) {
    let safe_w = (vp_w - 24.0).max(320.0);
    let safe_h = (vp_h - 32.0).max(320.0);
    if expanded {
        return (
            (vp_w * 0.92).min(860.0).clamp(360.0, safe_w),
            (vp_h * 0.92).clamp(360.0, safe_h),
        );
    }
    let w = (vp_w * 0.92).min(680.0).min(safe_w).max(320.0_f32.min(safe_w));
    let h = (vp_h * 0.86).clamp(420.0, 720.0).min(safe_h);
    (w, h)
}

/// 判断点选内置功能时是否应自动回填显示名称（仅当用户未手动自定义名称时自动回填）
pub(super) fn should_auto_fill_gesture_name(
    cur_name: &str,
    last_auto_name: &str,
    prev_builtin_label: Option<&str>,
) -> bool {
    let cur = cur_name.trim();
    if cur.is_empty() {
        return true;
    }
    let last = last_auto_name.trim();
    if !last.is_empty() && cur == last {
        return true;
    }
    prev_builtin_label
        .map(str::trim)
        .is_some_and(|prev| !prev.is_empty() && cur == prev)
}

fn is_capture_ocr_builtin_cmd(index: usize) -> bool {
    matches!(index, 10 | 11 | 18 | 53 | 59 | 54 | 57 | 60 | 61)
}

fn matches_extra_ocr_silent_copy(query: &str, group_str: &str) -> bool {
    if BUILTIN_COMMANDS.len() > EXTRA_BUILTIN_CMD_OCR_SILENT_COPY.index
        || !matches!(group_str, "all" | "capture_ocr" | "tools")
    {
        return false;
    }
    let q = query.trim().to_ascii_lowercase();
    q.is_empty()
        || builtin_command_label(59).to_ascii_lowercase().contains(&q)
        || EXTRA_BUILTIN_CMD_OCR_SILENT_COPY.label_en.to_ascii_lowercase().contains(&q)
        || EXTRA_BUILTIN_CMD_OCR_SILENT_COPY.keywords.contains(&q)
        || q == "59"
}

/// 根据当前表单状态推导有效显示名称（用于焦点 ③ 折叠栏右侧摘要回显）
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_effective_action_display_name(
    raw_name: &str,
    atype: i64,
    cur_bcmd_id: i64,
    cur_ks: &str,
    cur_prog: &str,
    cur_shell_type: &str,
    cur_shell_cmd: &str,
    cur_send_text: &str,
) -> String {
    let trimmed = raw_name.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    match atype {
        2 if (0..=MAX_BUILTIN_COMMAND_ID).contains(&cur_bcmd_id) => {
            builtin_command_label(cur_bcmd_id)
        }
        2 => i18n::tr_zh_str("内置功能"),
        0 => {
            let ks = cur_ks.trim();
            if ks.is_empty() { i18n::t_or_str("", "快捷键", "Shortcut") } else { ks.to_string() }
        }
        6 => {
            let first: String = cur_send_text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("")
                .chars()
                .take(16)
                .collect();
            if first.is_empty() { i18n::t_or_str("", "键入文本", "Type Text") } else { first }
        }
        3 => {
            let prog = cur_prog.trim();
            if prog.is_empty() {
                i18n::tr_zh_str("启动应用")
            } else {
                prog.rsplit(['\\', '/']).next().unwrap_or(prog).to_string()
            }
        }
        4 => {
            if cur_shell_cmd.trim().is_empty() {
                cur_shell_type.to_string()
            } else {
                i18n::tr_zh_str("终端命令")
            }
        }
        1 => i18n::tr_zh_str("Lua 脚本"),
        5 => i18n::tr_zh_str("禁用此手势"),
        _ => String::new(),
    }
}

/// 生成焦点 ③ 折叠栏右侧轻柔摘要（如 `显示名：区域截图 · 已填备注 · 高级 ×1`）
pub(super) fn build_meta_adv_summary(
    effective_name: &str,
    has_desc: bool,
    active_adv_count: usize,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    let nm = effective_name.trim();
    if !nm.is_empty() {
        parts.push(fmt_bilingual("显示名：{{name}}", "Name: {{name}}", &[("name", nm)]));
    }
    if has_desc {
        parts.push(i18n::t_or_str("", "已填备注", "Note set"));
    }
    if active_adv_count > 0 {
        let cnt = active_adv_count.to_string();
        parts.push(fmt_bilingual("高级 ×{{count}}", "Adv ×{{count}}", &[("count", cnt.as_str())]));
    }
    parts.join(" · ")
}

fn editor_caption(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .text_size(fpx(TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(text.into())
}

fn editor_card(border_color: Hsla, pal: GpuiPalette) -> Div {
    v_flex()
        .w_full()
        .flex_shrink_0()
        .p(px(16.0))
        .rounded(px(R_CARD))
        .bg(pal.surface_bg)
        .border_1()
        .border_color(border_color)
}

fn mono_pill(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    div()
        .flex_shrink_0()
        .px(px(6.5))
        .py(px(1.5))
        .rounded(px(R_CHIP))
        .bg(pal.control_track)
        .font_family(cached_mono_font_family())
        .text_size(fpx(TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_muted)
        .child(text.into())
}

/// 打包编辑器全部 14 个输入实体句柄，便于高内聚拆分 3 大焦点卡片
struct GestureEditorInputs {
    code: Entity<InputState>,
    name: Entity<InputState>,
    desc: Entity<InputState>,
    keystroke: Entity<InputState>,
    builtin_cmd: Entity<InputState>,
    builtin_param: Entity<InputState>,
    prog_path: Entity<InputState>,
    prog_args: Entity<InputState>,
    match_cmd: Entity<InputState>,
    match_title: Entity<InputState>,
    shell_dir: Entity<InputState>,
    shell_cmd: Entity<TextareaState>,
    lua: Entity<TextareaState>,
    send_text: Entity<TextareaState>,
}

impl SettingsAppView {
    /// 获取或初始化手势编辑器全部 14 个输入控件（11 单行 + 3 多行）
    fn acquire_gesture_editor_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> GestureEditorInputs {
        GestureEditorInputs {
            code: self.get_or_create_input(
                "gst-edit-code",
                &i18n::tr_zh_str("手势编码（如 D-R / Middle+L / LeftEdge+WheelUp）"),
                window,
                cx,
            ),
            name: self.get_or_create_input(
                "gst-edit-name",
                &i18n::tr_zh_str("动作显示名称（如 关闭标签页 / 区域截图）"),
                window,
                cx,
            ),
            desc: self.get_or_create_input(
                "gst-edit-desc",
                &i18n::tr_zh_str("动作说明备注（可选）"),
                window,
                cx,
            ),
            keystroke: self.get_or_create_input(
                "gst-edit-keystroke",
                &i18n::tr_zh_str("组合键（如 Alt+Left / Ctrl+W / Win+Tab）"),
                window,
                cx,
            ),
            builtin_cmd: self.get_or_create_input(
                "gst-edit-builtin-cmd",
                &i18n::tr_zh_str("请选择下方内置功能"),
                window,
                cx,
            ),
            builtin_param: self.get_or_create_input(
                "gst-edit-builtin-param",
                &i18n::t_or_str(
                    "",
                    "可选参数（分屏布局 / 工作区 / 动作流 ID）",
                    "Optional param (layout / workspace / workflow ID)",
                ),
                window,
                cx,
            ),
            prog_path: self.get_or_create_input(
                "gst-edit-prog-path",
                &i18n::tr_zh_str("程序路径或命令（如 notepad.exe / C:\\...）"),
                window,
                cx,
            ),
            prog_args: self.get_or_create_input(
                "gst-edit-prog-args",
                &i18n::tr_zh_str("启动参数（可选）"),
                window,
                cx,
            ),
            match_cmd: self.get_or_create_input(
                "gst-edit-match-cmdline",
                &i18n::t_or_str("", "命令行关键字（如 --profile）", "Command-line keyword (e.g. --profile)"),
                window,
                cx,
            ),
            match_title: self.get_or_create_input(
                "gst-edit-match-title",
                &i18n::t_or_str("", "窗口标题关键字", "Window title keyword"),
                window,
                cx,
            ),
            shell_dir: self.get_or_create_input(
                "gst-edit-shell-workdir",
                &i18n::tr_zh_str("自定义工作目录（如 D:\\Projects，支持 {{dir}}）"),
                window,
                cx,
            ),
            shell_cmd: self.get_or_create_textarea(
                "gst-edit-shell-cmd-area",
                &i18n::t_or_str("", "输入 Shell 命令（支持下方上下文变量，保持窗口模式可留空）", "Enter shell commands (supports variables below; leave blank to just open shell)"),
                3,
                8,
                window,
                cx,
            ),
            lua: self.get_or_create_textarea(
                "gst-edit-lua-area",
                &i18n::t_or_str(
                    "gesture.lua.placeholder",
                    "-- Lua 本地自动化脚本示例（兼容旧版 easy.* / tools3000.*）\nt3k.toast(\"Hello from Tools3000!\")",
                    "-- Lua local automation script example (compatible with legacy easy.* / tools3000.*)\nt3k.toast(\"Hello from Tools3000!\")",
                ),
                4,
                12,
                window,
                cx,
            ),
            send_text: self.get_or_create_textarea(
                "gst-edit-send-text",
                &i18n::t_or_str(
                    "",
                    "输入要直接键入的文本内容（模拟按键逐字输出，不占用也不覆盖剪贴板）",
                    "Enter text to type directly (sends Unicode keystrokes without altering clipboard)",
                ),
                3,
                8,
                window,
                cx,
            ),
        }
    }

    /// 触发原生屏幕手势录制（若离线则优雅切至「手动微调」模式）
    fn start_gesture_screen_recording(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::tr_zh_str("请从主程序启动以使用屏幕原生手势录制；当前可展开下方手动微调"),
                true,
            ));
            self.ui_strings
                .insert("gst_trigger_mode".into(), GestureTriggerMode::Manual.as_str().into());
            cx.notify();
            return;
        }
        self.ui_flags.insert("gst_screen_recording".into(), true);
        call_rpc_fire_and_forget("settings", "gesture.startScreenRecord", json!({}));
        self.toast_text = Some((
            i18n::tr_zh_str("已开启屏幕录制：请直接在屏幕任意位置或边缘划出手势 / 滚轮（Esc 取消）"),
            false,
        ));
        cx.notify();
    }

    /// 校验并构造 7 类动作的落盘 JSON 载荷
    fn build_gesture_action_payload(
        &self,
        inp: &GestureEditorInputs,
        is_edit: bool,
        cx: &Context<Self>,
    ) -> Result<Value, String> {
        let raw_name = inp.name.read(cx).value().trim().to_string();
        let raw_desc = inp.desc.read(cx).value().trim().to_string();
        let atype = self.control_pages.gesture_edit_action_type;
        let cur_bcmd_str = inp.builtin_cmd.read(cx).value().trim().to_string();
        let desc = if is_edit {
            let orig_type = self
                .ui_strings
                .get("gst_edit_orig_type")
                .and_then(|s| s.parse::<i64>().ok());
            let orig_bcmd = self.ui_strings.get("gst_edit_orig_bcmd").map(String::as_str).unwrap_or("");
            let orig_desc = self.ui_strings.get("gst_edit_orig_desc").map(String::as_str).unwrap_or("");
            let changed = orig_type.is_some_and(|ot| ot != atype)
                || (atype == 2 && !orig_bcmd.is_empty() && orig_bcmd != cur_bcmd_str);
            if changed && raw_desc == orig_desc { String::new() } else { raw_desc }
        } else {
            raw_desc
        };

        match atype {
            0 => {
                let ks = inp.keystroke.read(cx).value().trim().to_string();
                if ks.is_empty() {
                    return Err(i18n::tr_zh_str("请填写或录制要模拟发送的快捷键组合"));
                }
                let nm = if raw_name.is_empty() { ks.clone() } else { raw_name };
                Ok(json!({ "type": 0, "name": nm, "description": desc, "keyStroke": ks }))
            }
            1 => {
                let lua = inp.lua.read(cx).value().trim().to_string();
                if lua.is_empty() {
                    return Err(i18n::tr_zh_str("请填写要执行的 Lua 脚本代码"));
                }
                let nm = if raw_name.is_empty() { i18n::tr_zh_str("Lua 自动化脚本") } else { raw_name };
                let perms = json!(extract_lua_permissions(self.ui_values.get("gst_edit_lua_perms")));
                Ok(json!({
                    "type": 1, "name": nm, "description": desc, "luaScript": lua, "permissions": perms,
                }))
            }
            2 => {
                let Ok(b_idx) = cur_bcmd_str.parse::<i64>() else {
                    return Err(i18n::tr_zh_fmt_str(
                        "请选择或输入有效的内置命令编号（0-{{MAX_BUILTIN_COMMAND_ID}}）",
                        &[("MAX_BUILTIN_COMMAND_ID", &MAX_BUILTIN_COMMAND_ID.to_string())],
                    ));
                };
                if !(0..=MAX_BUILTIN_COMMAND_ID).contains(&b_idx) {
                    return Err(i18n::tr_zh_fmt_str(
                        "内置命令编号超出合法范围（0-{{MAX_BUILTIN_COMMAND_ID}}）",
                        &[("MAX_BUILTIN_COMMAND_ID", &MAX_BUILTIN_COMMAND_ID.to_string())],
                    ));
                }
                let bparam = inp.builtin_param.read(cx).value().trim().to_string();
                let nm = if raw_name.is_empty() { builtin_command_label(b_idx) } else { raw_name };
                let mut obj = json!({ "type": 2, "name": nm, "description": desc, "builtinCmd": b_idx });
                if !bparam.is_empty() {
                    if let Some(m) = obj.as_object_mut() {
                        m.insert("builtinParam".into(), json!(bparam));
                    }
                }
                Ok(obj)
            }
            3 => {
                let ppath = inp.prog_path.read(cx).value().trim().to_string();
                if ppath.is_empty() {
                    return Err(i18n::tr_zh_str("请填写要运行的程序路径或命令名"));
                }
                let pargs = inp.prog_args.read(cx).value().trim().to_string();
                let mcmd = inp.match_cmd.read(cx).value().trim().to_string();
                let mtitle = inp.match_title.read(cx).value().trim().to_string();
                let rmode = self
                    .ui_strings
                    .get("gst_edit_run_mode")
                    .cloned()
                    .unwrap_or_else(|| "always_new".to_string());
                let nm = if raw_name.is_empty() { ppath.clone() } else { raw_name };
                let mut obj = json!({
                    "type": 3, "name": nm, "description": desc,
                    "programPath": ppath, "programArgs": pargs, "runMode": rmode,
                });
                if let Some(m) = obj.as_object_mut() {
                    if !mcmd.is_empty() { m.insert("matchCmdLine".into(), json!(mcmd)); }
                    if !mtitle.is_empty() { m.insert("matchTitle".into(), json!(mtitle)); }
                }
                Ok(obj)
            }
            5 => {
                let nm = if raw_name.is_empty() { i18n::tr_zh_str("禁用此手势") } else { raw_name };
                Ok(json!({ "type": 5, "name": nm, "description": desc }))
            }
            6 => {
                let txt = inp.send_text.read(cx).value().to_string();
                if txt.is_empty() {
                    return Err(i18n::t_or_str(
                        "",
                        "请输入要直接键入的文本内容",
                        "Please enter the text to type",
                    ));
                }
                let nm = if raw_name.is_empty() {
                    let first: String = txt
                        .lines()
                        .map(str::trim)
                        .find(|l| !l.is_empty())
                        .unwrap_or("")
                        .chars()
                        .take(20)
                        .collect();
                    if first.is_empty() { i18n::t_or_str("", "键入文本", "Type Text") } else { first }
                } else {
                    raw_name
                };
                Ok(json!({ "type": 6, "name": nm, "description": desc, "text": txt }))
            }
            _ => {
                let scmd = inp.shell_cmd.read(cx).value().trim().to_string();
                let stype = self.ui_strings.get("gst_edit_shell_type").cloned().unwrap_or_else(|| "powershell".into());
                let sstyle = self.ui_strings.get("gst_edit_shell_style").cloned().unwrap_or_else(|| "keep_open".into());
                let swdmode = self.ui_strings.get("gst_edit_shell_wdmode").cloned().unwrap_or_else(|| "context_window".into());
                let sdir = inp.shell_dir.read(cx).value().trim().to_string();
                let swt = *self.ui_flags.get("gst_edit_shell_wt").unwrap_or(&false);
                let sadmin = *self.ui_flags.get("gst_edit_shell_admin").unwrap_or(&false);
                if scmd.is_empty() && sstyle != "keep_open" {
                    return Err(i18n::tr_zh_str(
                        "非保持窗口模式下请填写要执行的 Shell 命令（或切换为 keep_open 直接打开终端）",
                    ));
                }
                let nm = if raw_name.is_empty() {
                    if scmd.is_empty() {
                        i18n::tr_zh_fmt_str("打开 {{stype}} 终端", &[("stype", &stype)])
                    } else {
                        i18n::tr_zh_str("Shell 命令")
                    }
                } else {
                    raw_name
                };
                let mut obj = json!({
                    "type": 4, "name": nm, "description": desc,
                    "shellType": stype, "shellCommand": scmd,
                    "shellWorkingDirMode": swdmode, "shellWindowStyle": sstyle,
                    "shellRunAsAdmin": sadmin, "shellUseWindowsTerminal": swt,
                });
                if !sdir.is_empty() {
                    if let Some(m) = obj.as_object_mut() {
                        m.insert("shellWorkingDir".into(), json!(sdir));
                    }
                }
                Ok(obj)
            }
        }
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2.0 鼠标手势新建 / 编辑居中悬浮模态窗（单焦点因果流：1.触发 -> 2.动作 -> 3.折叠元信息）
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_gesture_editor_modal(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.control_pages.gesture_editor_open {
            return None;
        }
        self.drain_gesture_shapes_async(window, cx);
        let inp = self.acquire_gesture_editor_inputs(window, cx);

        if let Some(captured) = self.ui_values.remove("gst_screen_record_captured") {
            if let Some(code_str) = captured.get("code").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                let owned = code_str.to_string();
                let next_mode = detect_trigger_mode_from_code(&owned);
                self.ui_strings.insert("gst_trigger_mode".into(), next_mode.as_str().into());
                if next_mode == GestureTriggerMode::Shape {
                    self.control_pages.gesture_shapes_state.library_open = true;
                }
                inp.code.update(cx, |s, cx| s.set_value(owned, window, cx));
            }
        }

        let is_screen_recording = self.ui_flags.get("gst_screen_recording").copied().unwrap_or(false);
        let was_screen_recording = self.ui_flags.get("gst_prev_screen_recording").copied().unwrap_or(false);
        self.ui_flags.insert("gst_prev_screen_recording".into(), is_screen_recording);
        let active_profile = self
            .control_pages.gesture_profiles
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some(self.control_pages.gesture_active_profile_name.as_str()))
            .or_else(|| self.control_pages.gesture_profiles.iter().find(|p| p.get("name").and_then(Value::as_str) == Some("default")))
            .or_else(|| self.control_pages.gesture_profiles.first())
            .cloned();
        let active_profile_name = active_profile
            .as_ref()
            .and_then(|p| p.get("name").and_then(Value::as_str))
            .unwrap_or(if self.control_pages.gesture_active_profile_name.is_empty() { "default" } else { self.control_pages.gesture_active_profile_name.as_str() })
            .to_string();
        let active_trigger_states = active_profile.as_ref().and_then(|p| p.get("triggerStates")).cloned().unwrap_or_else(|| json!({}));
        let mappings: Vec<Value> = active_profile.as_ref().and_then(|p| p.get("mappings")).and_then(Value::as_array).cloned().unwrap_or_default();

        let cur_code_preview = inp.code.read(cx).value().to_string();
        if was_screen_recording && !is_screen_recording && !cur_code_preview.trim().is_empty() {
            let detected = detect_trigger_mode_from_code(&cur_code_preview);
            self.ui_strings.insert("gst_trigger_mode".into(), detected.as_str().into());
        }
        let trigger_mode = GestureTriggerMode::from_str_or_code(
            self.ui_strings.get("gst_trigger_mode").map(String::as_str),
            &cur_code_preview,
        );
        if trigger_mode == GestureTriggerMode::Shape {
            self.control_pages.gesture_shapes_state.library_open = true;
        }

        let vp = window.viewport_size();
        let gst_expanded = *self.ui_flags.get("gst_editor_expanded").unwrap_or(&false);
        let (modal_w, modal_h) = resolve_gesture_editor_modal_bounds(f32::from(vp.width), f32::from(vp.height), gst_expanded);
        let is_narrow = modal_w < 540.0;
        let is_edit = self.control_pages.gesture_editing_idx.is_some();

        let trigger_hero_card = self.render_gesture_trigger_hero_card(
            &inp, trigger_mode, &cur_code_preview, &mappings, is_screen_recording, is_narrow, pal, window, cx,
        );
        let action_card = self.render_gesture_action_card(&inp, is_narrow, pal, window, cx);
        let meta_adv_card = self.render_gesture_meta_adv_card(&inp, is_narrow, pal, cx);

        let prof_name_for_save = active_profile_name.clone();
        let mappings_for_save = mappings;
        let triggers_for_save = active_trigger_states;

        Some(
            div()
                .id("gst-editor-modal-backdrop")
                .absolute().inset_0().bg(pal.modal_scrim).occlude()
                .flex().items_center().justify_center().p(px(20.0))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if !this.ui_flags.get("gst_screen_recording").copied().unwrap_or(false) {
                        this.close_gesture_editor(cx);
                    }
                }))
                .child(
                    v_flex()
                        .id("gst-editor-modal-card")
                        .w(px(modal_w)).max_w_full().h(px(modal_h)).max_h(px(modal_h))
                        .rounded(px(R_OVERLAY)).bg(pal.overlay_bg).border_1()
                        .border_color(if is_screen_recording { pal.accent } else { pal.overlay_border })
                        .shadow(floating_shadows(pal.dark)).overflow_hidden()
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.cancel_hotkey_recording_from_outside_mouse_down(cx);
                        }))
                        // ── 固定顶栏（双击放大/还原） ──
                        .child(
                            super::settings_modals::attach_modal_header_double_click(
                                h_dir().flex_shrink_0().px(px(20.0)).py(px(13.0))
                                    .border_b_1().border_color(pal.divider)
                                    .items_center().justify_between().gap(px(10.0)),
                                "gst_editor_expanded",
                                cx,
                            )
                            .child(
                                h_dir().flex_1().min_w_0().gap(px(10.0)).items_center()
                                    .child(
                                        div().size(px(28.0)).flex_shrink_0().rounded(px(8.0))
                                            .bg(pal.accent_soft).border_1().border_color(pal.accent_border)
                                            .flex().items_center().justify_center()
                                            .child(lucide_svg("mouse", 14.5).text_color(pal.accent_text)),
                                    )
                                    .child(
                                        div().text_size(fpx(TYPE_SUBHEAD)).font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(if is_edit { i18n::tr_zh_str("编辑手势规则") } else { i18n::tr_zh_str("新建手势规则") }),
                                    )
                                    .child(micro_tag(gesture_profile_display_name(&active_profile_name), false, pal)),
                            )
                            .child(
                                super::settings_modals::stop_modal_header_double_click(
                                    h_dir().flex_shrink_0().gap(px(4.0)).items_center(),
                                )
                                .child(self.render_modal_expand_button("gst-ed-expand", "gst_editor_expanded", cx))
                                .child(
                                    icon_button("gst-ed-cancel", "x", i18n::tr_zh_str("关闭 (Esc)"), 28.0)
                                        .on_click(cx.listener(|this, _, _, cx| this.close_gesture_editor(cx))),
                                ),
                            ),
                        )
                        // ── 唯一单列顺滑垂直滚轴正文（零双滚轴打架、零顶部裁切） ──
                        .child(
                            div().id("gst-editor-modal-body").flex_1().min_h_0().w_full().overflow_y_scrollbar()
                                .child(
                                    v_flex().w_full().px(px(20.0)).py(px(18.0))
                                        .gap(px(14.0))
                                        .child(trigger_hero_card)
                                        .child(action_card)
                                        .child(meta_adv_card),
                                ),
                        )
                        // ── 极简固定底栏：取消 + 保存 ──
                        .child(
                            h_dir().flex_shrink_0().px(px(20.0)).py(px(12.0))
                                .bg(pal.surface_bg).rounded_b(px(R_OVERLAY - 1.0))
                                .border_t_1().border_color(pal.divider)
                                .items_center().justify_end().gap(px(8.0))
                                .child(
                                    std_button("gst-ed-footer-cancel", i18n::tr_zh_str("取消"), BTN_H_STANDARD)
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| this.close_gesture_editor(cx))),
                                )
                                .child(
                                    std_button(
                                        "gst-ed-save",
                                        if is_edit { i18n::tr_zh_str("保存修改") } else { i18n::tr_zh_str("添加到当前配置") },
                                        BTN_H_STANDARD,
                                    )
                                    .primary()
                                    .icon(t3k_btn_icon("check"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let code = inp.code.read(cx).value().trim().to_string();
                                        if code.is_empty() {
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("请先在屏幕绘制或输入手势轨迹编码（如 D-R / Middle+L）"),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let action_obj = match this.build_gesture_action_payload(&inp, is_edit, cx) {
                                            Ok(v) => v,
                                            Err(msg) => {
                                                this.toast_text = Some((msg, true));
                                                cx.notify();
                                                return;
                                            }
                                        };
                                        let mut next_mappings = mappings_for_save.clone();
                                        let keep_enabled = this
                                            .control_pages.gesture_editing_idx
                                            .and_then(|ei| next_mappings.get(ei))
                                            .and_then(|m| m.get("enabled"))
                                            .and_then(Value::as_bool)
                                            .unwrap_or(true);
                                        let new_entry = json!({
                                            "enabled": keep_enabled,
                                            "instantExecute": this.control_pages.gesture_edit_instant,
                                            "silentToast": this.control_pages.gesture_edit_silent,
                                            "gestureCode": code,
                                            "action": action_obj,
                                        });
                                        if let Some(ei) = this.control_pages.gesture_editing_idx.take() {
                                            if ei < next_mappings.len() { next_mappings[ei] = new_entry; } else { next_mappings.push(new_entry); }
                                        } else if let Some(pos) = next_mappings.iter().position(|m| {
                                            m.get("gestureCode").and_then(Value::as_str).map(|c| c.eq_ignore_ascii_case(&code)).unwrap_or(false)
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
                                        let saved_enabled_rocker = keep_enabled && is_rocker_gesture_code(&code);
                                        if saved_enabled_rocker {
                                            let was_on = this.domains.get("gesture").and_then(|v| v.get("enableRockerGestures")).and_then(Value::as_bool).unwrap_or(true);
                                            let dom = this.domains.entry("gesture".into()).or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "enableRockerGestures", json!(true));
                                            if !was_on && is_ipc_connected() {
                                                call_rpc_fire_and_forget("settings", "gesture.updateSettings", json!({ "enableRockerGestures": true }));
                                            }
                                        }
                                        this.close_gesture_editor(cx);
                                        this.invoke_host_action_and_refresh(
                                            "gesture.updateProfile",
                                            json!({
                                                "name": prof_name_for_save,
                                                "mappings": next_mappings,
                                                "triggerStates": next_triggers,
                                            }),
                                            if saved_enabled_rocker {
                                                i18n::t_or_str(
                                                    "gesture.rocker.savedAutoEnabled",
                                                    "已保存双键摇杆手势并自动开启摇杆总开关",
                                                    "Saved rocker gesture and automatically enabled Rocker Gestures",
                                                )
                                            } else {
                                                i18n::tr_zh_str("已保存手势映射规则并自动启用对应触发源")
                                            },
                                            "gesture",
                                            cx,
                                        );
                                    })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2.1 焦点 ①：「1. 手势触发」英雄卡片（Hero Trigger Stage）
    // ═══════════════════════════════════════════════════════════════════════════
    #[allow(clippy::too_many_arguments)]
    fn render_gesture_trigger_hero_card(
        &mut self,
        inp: &GestureEditorInputs,
        mode: GestureTriggerMode,
        cur_code: &str,
        mappings: &[Value],
        is_screen_recording: bool,
        is_narrow: bool,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (prev_pfx, prev_track) = self.format_gesture_code_pretty_with_shapes(cur_code);
        let (cur_edge, cur_btn, cur_mods, cur_bare) = parse_gesture_code_parts(cur_code);
        let (cur_track, cur_suffix) = split_gesture_suffix(&cur_bare);
        let has_dir_track = is_direction_track_code(cur_track);
        let (exact_conflict, prefix_conflicts) =
            detect_gesture_conflicts(cur_code, mappings, self.control_pages.gesture_editing_idx, self.control_pages.gesture_edit_instant);

        let mode_tabs: [(GestureTriggerMode, String); 4] = [
            (GestureTriggerMode::Draw, i18n::t_or_str("", "画轨迹", "Draw Stroke")),
            (GestureTriggerMode::Rocker, i18n::t_or_str("", "双键摇杆", "Rocker")),
            (GestureTriggerMode::Shape, i18n::t_or_str("", "几何图形", "Shapes")),
            (GestureTriggerMode::Manual, i18n::t_or_str("", "手动微调", "Manual")),
        ];

        let mode_body: AnyElement = match mode {
            GestureTriggerMode::Draw => self.render_trigger_draw_stage(
                inp, cur_code, &prev_pfx, &prev_track, cur_btn, cur_suffix,
                has_dir_track, !cur_code.trim().is_empty(), is_screen_recording, pal, cx,
            ),
            GestureTriggerMode::Rocker => self.render_trigger_rocker_stage(inp, cur_code, is_narrow, pal, cx),
            GestureTriggerMode::Shape => self
                .render_gesture_shape_library_section(&inp.code, cur_code, pal, window, cx)
                .into_any_element(),
            GestureTriggerMode::Manual => self.render_trigger_manual_stage(
                inp, cur_edge, cur_btn, &cur_mods, cur_track, cur_suffix, has_dir_track, pal, cx,
            ),
        };

        editor_card(if is_screen_recording { pal.accent } else { pal.border_hairline }, pal)
            .gap(px(12.0))
            .child(
                h_dir().w_full().items_center().justify_between().flex_wrap().gap(px(8.0))
                    .child(
                        h_dir().gap(px(8.0)).items_center()
                            .child(
                                div().text_size(fpx(TYPE_BODY)).font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or("", "1. 手势触发", "1. Gesture Trigger")),
                            )
                            .when(is_screen_recording, |r| {
                                r.child(pulsing_status_pill("gst-scr-rec-pill", pal.accent, i18n::tr_zh_str("等待屏幕绘制"), pal))
                            }),
                    )
                    .child(segmented_track(pal).children(mode_tabs.into_iter().map(|(m, label)| {
                        segmented_item(
                            SharedString::from(format!("gst-trig-mode-{}", m.as_str())),
                            label,
                            mode == m,
                            26.0,
                            pal,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_strings.insert("gst_trigger_mode".into(), m.as_str().into());
                            if m == GestureTriggerMode::Shape {
                                this.control_pages.gesture_shapes_state.library_open = true;
                            }
                            cx.notify();
                        }))
                    }))),
            )
            .child(mode_body)
            .when_some(exact_conflict, |box_c, conflict_name| {
                box_c.child(div().flex_shrink_0().child(notice_banner(
                    "circle-alert",
                    pal.danger,
                    i18n::tr_zh_fmt_str("手势轨迹冲突：与现有规则「{{conflict_name}}」完全重合", &[("conflict_name", &conflict_name)]),
                    i18n::tr_zh_str("继续保存将覆盖该条同名轨迹的映射；如不希望覆盖，请重新在屏幕绘制或微调触发按键/边缘。"),
                    pal,
                )))
            })
            .when(!prefix_conflicts.is_empty(), |box_c| {
                let joined = prefix_conflicts.join("、");
                box_c.child(div().flex_shrink_0().child(notice_banner(
                    "info",
                    pal.warning,
                    i18n::tr_zh_str("即时触发可能导致手势抢占"),
                    i18n::tr_zh_fmt_str(
                        "与以下规则互为前缀且存在「即时触发」：{{joined}}。划出更长手势时可能会被短轨迹提前截断触发。",
                        &[("joined", &joined)],
                    ),
                    pal,
                )))
            })
    }

    /// 焦点 ① · 模式 A：「画轨迹」默认首屏居中舞台（无方向轨迹时 100% 隐藏末端修饰键）
    #[allow(clippy::too_many_arguments)]
    fn render_trigger_draw_stage(
        &self,
        inp: &GestureEditorInputs,
        cur_code: &str,
        prev_pfx: &str,
        prev_track: &str,
        cur_btn: &'static str,
        cur_suffix: Option<&'static str>,
        has_dir_track: bool,
        has_code: bool,
        is_screen_recording: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let preview_el = self.render_gesture_code_or_shape_preview(
            SharedString::from(format!("gst-ed-stage-{}", cur_code)),
            cur_code,
            GesturePreviewOptions {
                width: 224.0,
                height: 106.0,
                animate: true,
                dimmed: false,
                highlighted: is_screen_recording,
                show_studio_grid: true,
            },
            pal,
        );
        let suffix_bar_open = self.ui_flags.get("gst_suffix_bar_open").copied().unwrap_or(DEFAULT_SUFFIX_BAR_OPEN);
        let code_in_rerecord = inp.code.clone();
        let code_in_suf_clear = inp.code.clone();
        let code_in_suf_pick = inp.code.clone();

        v_flex().w_full().gap(px(10.0))
            .child(
                v_flex().w_full().items_center().py(px(4.0)).gap(px(10.0))
                    .child(preview_el)
                    .child(
                        h_dir().items_center().justify_center().flex_wrap().gap(px(6.0))
                            .when(!has_code, |r| {
                                r.child(editor_caption(
                                    if is_screen_recording {
                                        i18n::t_or("", "请在屏幕任意位置划出轨迹或边缘滚轮（按 Esc 取消）", "Draw a stroke or edge gesture anywhere on screen (Esc to cancel)")
                                    } else {
                                        i18n::t_or("", "点击下方按钮，在屏幕上直接划出手势轨迹", "Click below to draw your gesture directly on screen")
                                    },
                                    pal.text_muted,
                                ))
                            })
                            .when(has_code, |r| {
                                r.when(!prev_pfx.is_empty(), |row| row.child(micro_tag(prev_pfx.to_string(), false, pal)))
                                    .child(micro_tag(prev_track.to_string(), true, pal))
                                    .child(mono_pill(ltr_isolate(cur_code.trim()), pal))
                            }),
                    )
                    .child(
                        h_dir().items_center().justify_center().flex_wrap().gap(px(8.0))
                            .child(if is_screen_recording {
                                std_button("gst-cancel-screen-rec", i18n::tr_zh_str("取消屏幕录制 (Esc)"), BTN_H_STANDARD)
                                    .outline().icon(t3k_btn_icon("x"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ui_flags.insert("gst_screen_recording".into(), false);
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget("settings", "gesture.cancelScreenRecord", json!({}));
                                        }
                                        cx.notify();
                                    }))
                            } else {
                                std_button("gst-start-screen-rec", i18n::tr_zh_str("在屏幕上直接绘制手势"), BTN_H_STANDARD)
                                    .primary().icon(t3k_btn_icon("mouse"))
                                    .on_click(cx.listener(|this, _, _, cx| this.start_gesture_screen_recording(cx)))
                            })
                            .when(has_code && !is_screen_recording, |row| {
                                row.child(
                                    std_button("gst-rerecord-stroke", i18n::t_or_str("", "重录", "Re-record"), BTN_H_STANDARD)
                                        .ghost().icon(t3k_btn_icon("rotate-ccw"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            code_in_rerecord.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.ui_flags.insert("gst_suffix_bar_open".into(), false);
                                            this.start_gesture_screen_recording(cx);
                                        })),
                                )
                            }),
                    ),
            )
            // 仅在存在方向轨迹时呈现极轻一行可展开末端修饰键（无轨迹时 100% 隐藏）
            .when(has_dir_track, |col| {
                col.child(flat_divider(pal)).child(
                    v_flex().w_full().gap(px(8.0))
                        .child(
                            h_dir().w_full().items_center().justify_between().gap(px(8.0))
                                .child(
                                    h_dir().id("gst-suffix-expand-toggle")
                                        .gap(px(6.0)).items_center().cursor_pointer()
                                        .px(px(6.0)).py(px(3.0)).rounded(px(R_CONTROL))
                                        .hover(move |s| s.bg(pal.wash))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let cur = this.ui_flags.get("gst_suffix_bar_open").copied().unwrap_or(DEFAULT_SUFFIX_BAR_OPEN);
                                            this.ui_flags.insert("gst_suffix_bar_open".into(), !cur);
                                            cx.notify();
                                        }))
                                        .child(lucide_svg("layers", 13.0).text_color(if cur_suffix.is_some() { pal.accent_text } else { pal.text_muted }))
                                        .child(editor_caption(
                                            if cur_suffix.is_some() {
                                                i18n::t_or("", "末端按键/滚轮", "End Button / Wheel")
                                            } else {
                                                i18n::t_or("", "追加末端按键/滚轮", "Append End Button / Wheel")
                                            },
                                            if cur_suffix.is_some() { pal.text_primary } else { pal.text_secondary },
                                        ))
                                        .when_some(cur_suffix, |r, suf| r.child(micro_tag(format_stroke_suffix_label(suf), true, pal)))
                                        .child(
                                            lucide_svg(if suffix_bar_open { "chevron-down" } else { icon_chevron_forward() }, 12.5)
                                                .text_color(pal.text_muted),
                                        ),
                                )
                                .when(cur_suffix.is_some(), |r| {
                                    r.child(
                                        std_button("gst-suffix-clear-btn", i18n::t_or_str("", "清除", "Clear"), BTN_H_COMPACT)
                                            .ghost().icon(t3k_btn_icon("x"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let cur = code_in_suf_clear.read(cx).value().to_string();
                                                let next = set_gesture_code_suffix(&cur, None);
                                                code_in_suf_clear.update(cx, |s, cx| s.set_value(next, window, cx));
                                                this.ui_flags.insert("gst_suffix_bar_open".into(), false);
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                        .when(suffix_bar_open, |box_c| {
                            box_c.child(self.render_stroke_suffix_pills(&code_in_suf_pick, has_dir_track, cur_btn, cur_suffix, true, pal, cx))
                        }),
                )
            })
            .into_any_element()
    }

    /// 渲染轨迹末端修饰键药丸行（画轨迹展开条与手动微调共用）
    #[allow(clippy::too_many_arguments)]
    fn render_stroke_suffix_pills(
        &self,
        code_inp: &Entity<InputState>,
        has_dir_track: bool,
        cur_btn: &'static str,
        cur_suffix: Option<&'static str>,
        auto_collapse: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        h_dir().w_full().min_w_0().flex_wrap().gap(px(6.0)).items_center().children(
            stroke_suffix_choices().into_iter().enumerate().map(|(si, (suf_opt, lbl))| {
                let disabled_tip = stroke_suffix_disabled_tip(has_dir_track, cur_btn, suf_opt);
                let enabled_opt = disabled_tip.is_none();
                let is_selected = has_dir_track && cur_suffix == suf_opt;
                let cin = code_inp.clone();
                h_dir()
                    .id(SharedString::from(format!("gst-stroke-suffix-{si}")))
                    .px(px(10.0)).h(px(27.0)).rounded(px(99.0)).gap(px(4.5)).items_center().border_1()
                    .when(is_selected, |el| el.bg(pal.accent_soft).border_color(pal.accent_border).cursor_pointer())
                    .when(!is_selected && enabled_opt, |el| {
                        el.bg(pal.surface_elevated).border_color(pal.border_hairline).cursor_pointer()
                            .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                    })
                    .when(!enabled_opt, |el| el.bg(pal.surface_elevated).border_color(pal.border_hairline).opacity(0.42).cursor_default())
                    .when_some(disabled_tip, |el, tip_txt| el.tooltip(move |w, cx| Tooltip::new(tip_txt.clone()).build(w, cx)))
                    .when(enabled_opt, |el| {
                        el.on_click(cx.listener(move |this, _, window, cx| {
                            let cur = cin.read(cx).value().to_string();
                            let next = set_gesture_code_suffix(&cur, suf_opt);
                            cin.update(cx, |s, cx| s.set_value(next, window, cx));
                            if auto_collapse {
                                this.ui_flags.insert("gst_suffix_bar_open".into(), false);
                            }
                            cx.notify();
                        }))
                    })
                    .when(is_selected, |r| r.child(lucide_svg("check", 11.5).text_color(pal.accent_text)))
                    .child(
                        div().text_size(fpx(TYPE_CAPTION))
                            .font_weight(if is_selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                            .text_color(if is_selected { pal.accent_text } else if enabled_opt { pal.text_secondary } else { pal.text_muted })
                            .child(lbl),
                    )
            }),
        )
    }

    /// 焦点 ① · 模式 B：「双键摇杆」4 选 1 卡片与推荐动作一键快填（精简无冗长底部说明）
    fn render_trigger_rocker_stage(
        &self,
        inp: &GestureEditorInputs,
        cur_code: &str,
        is_narrow: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_rocker_code = is_rocker_gesture_code(cur_code);
        let rocker_globally_enabled = self
            .domains.get("gesture").and_then(|v| v.get("enableRockerGestures")).and_then(Value::as_bool).unwrap_or(true);
        let cur_atype = self.control_pages.gesture_edit_action_type;
        let cur_ks_preview = inp.keystroke.read(cx).value().trim().to_string();
        let cur_bcmd_id = inp.builtin_cmd.read(cx).value().trim().parse::<i64>().unwrap_or(-1);
        let rocker_quick_actions = rocker_quick_actions_for(cur_code);
        let rocker_presets: [(&'static str, String, String); 4] = [
            ("RButton+LClick", i18n::t_or_str("gesture.rocker.rightTitle", "向右摇杆", "Right Rocker"), i18n::t_or_str("gesture.rocker.rightStep", "按住右键不松 → 轻点左键", "Hold Right button -> Tap Left click")),
            ("LButton+RClick", i18n::t_or_str("gesture.rocker.leftTitle", "向左摇杆", "Left Rocker"), i18n::t_or_str("gesture.rocker.leftStep", "按住左键不松（勿拖动）→ 轻点右键", "Hold Left button (no drag) -> Tap Right click")),
            ("RButton+MClick", i18n::t_or_str("gesture.rocker.middleTitle", "右中摇杆", "Right-Middle Rocker"), i18n::t_or_str("gesture.rocker.middleStep", "按住右键不松 → 轻点中键", "Hold Right button -> Tap Middle click")),
            ("LButton+MClick", i18n::t_or_str("gesture.rocker.leftMiddleTitle", "左中摇杆", "Left-Middle Rocker"), i18n::t_or_str("gesture.rocker.leftMiddleStep", "按住左键不松（勿拖动）→ 轻点中键", "Hold Left button (no drag) -> Tap Middle click")),
        ];
        let cols = if is_narrow { 1 } else { 2 };

        v_flex().w_full().gap(px(10.0))
            .when(is_rocker_code && !rocker_globally_enabled, |col| {
                col.child(
                    h_dir().w_full().px(px(10.0)).py(px(7.0)).rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated).border_1().border_color(pal.border_hairline)
                        .items_center().justify_between().gap(px(8.0))
                        .child(editor_caption(
                            i18n::t_or("", "全局摇杆总开关当前关闭，保存后将自动启用", "Global Rocker switch is off and will auto-enable on save"),
                            pal.text_secondary,
                        ))
                        .child(
                            std_button("gst-ed-enable-rocker", i18n::t_or_str("", "开启摇杆总开关", "Enable Rocker Gestures"), BTN_H_COMPACT)
                                .ghost().icon(t3k_btn_icon("check"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let dom = this.domains.entry("gesture".into()).or_insert_with(|| json!({}));
                                    write_dotted_value(dom, "enableRockerGestures", json!(true));
                                    this.invoke_host_action_and_refresh(
                                        "gesture.updateSettings",
                                        json!({ "enableRockerGestures": true }),
                                        i18n::t_or_str("", "已开启双键摇杆手势支持", "Enabled rocker gestures"),
                                        "gesture",
                                        cx,
                                    );
                                })),
                        ),
                )
            })
            .child(
                v_flex().w_full().gap(px(8.0)).children(rocker_presets.chunks(cols).enumerate().map(|(row_i, row_slice)| {
                    h_dir().w_full().gap(px(8.0)).children(row_slice.iter().enumerate().map(|(col_i, (rcode, rtitle, rstep))| {
                        let ri = row_i * cols + col_i;
                        let active = cur_code.trim().eq_ignore_ascii_case(rcode);
                        let cin = inp.code.clone();
                        let rc_val = (*rcode).to_string();
                        v_flex().id(SharedString::from(format!("gst-rocker-pill-{ri}")))
                            .flex_1().min_w_0().px(px(11.0)).py(px(9.0)).rounded(px(R_CONTROL)).gap(px(4.0))
                            .cursor_pointer().border_1()
                            .when(active, |el| el.bg(pal.accent_soft).border_color(pal.accent_border))
                            .when(!active, |el| el.bg(pal.surface_elevated).border_color(pal.border_hairline).hover(move |s| s.bg(pal.wash).border_color(pal.border_subtle)))
                            .on_click(cx.listener(move |_, _, window, cx| {
                                cin.update(cx, |s, cx| s.set_value(rc_val.clone(), window, cx));
                                cx.notify();
                            }))
                            .child(
                                h_dir().w_full().items_center().justify_between().gap(px(6.0))
                                    .child(
                                        div().text_size(fpx(TYPE_BODY)).font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if active { pal.accent_text } else { pal.text_primary })
                                            .child(rtitle.clone()),
                                    )
                                    .child(mono_pill(ltr_isolate(rcode), pal)),
                            )
                            .child(
                                div().w_full().whitespace_normal().line_height(spx(LH_CAPTION)).text_start_dir()
                                    .text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM)
                                    .text_color(if active { pal.accent_text } else { pal.text_secondary })
                                    .child(rstep.clone()),
                            )
                    }))
                })),
            )
            .when(is_rocker_code && !rocker_quick_actions.is_empty(), |card| {
                card.child(flat_divider(pal)).child(
                    v_flex().w_full().gap(px(6.0))
                        .child(
                            h_dir().items_center().gap(px(5.0))
                                .child(lucide_svg("sparkles", 12.5).text_color(pal.accent_text))
                                .child(
                                    div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(i18n::t_or("gesture.rocker.quickActionsTitle", "推荐高频动作 · 点选即填", "Recommended Actions · One-Click Fill")),
                                ),
                        )
                        .child(h_dir().w_full().flex_wrap().gap(px(6.0)).children(rocker_quick_actions.iter().map(|qa| {
                            let is_sel = match qa.action {
                                RockerActionTemplate::SendKeys(ks) => cur_atype == 0 && cur_ks_preview.eq_ignore_ascii_case(ks),
                                RockerActionTemplate::BuiltinCommand(idx) => cur_atype == 2 && cur_bcmd_id == idx as i64,
                            };
                            let label_txt = i18n::t_or_str(qa.label_i18n_key, qa.label_zh, qa.label_en);
                            let desc_fill = i18n::t_or_str(qa.desc_i18n_key, qa.desc_zh, qa.desc_en);
                            let name_fill = label_txt.clone();
                            let (ks_in, bcmd_in, name_in, desc_in) = (
                                inp.keystroke.clone(), inp.builtin_cmd.clone(), inp.name.clone(), inp.desc.clone(),
                            );
                            let act_tpl = qa.action;
                            let sub_badge = match qa.action {
                                RockerActionTemplate::SendKeys(ks) => Some(ks),
                                RockerActionTemplate::BuiltinCommand(_) => None,
                            };
                            h_dir().id(SharedString::from(format!("gst-rocker-qa-{}", qa.id)))
                                .px(px(9.0)).py(px(4.5)).rounded(px(R_CHIP + 2.0)).gap(px(5.0))
                                .items_center().cursor_pointer().border_1()
                                .when(is_sel, |el| el.bg(pal.accent_soft).border_color(pal.accent_border))
                                .when(!is_sel, |el| el.bg(pal.surface_elevated).border_color(pal.border_hairline).hover(move |s| s.bg(pal.wash).border_color(pal.accent_border)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    match act_tpl {
                                        RockerActionTemplate::SendKeys(ks) => {
                                            this.control_pages.gesture_edit_action_type = 0;
                                            ks_in.update(cx, |s, cx| s.set_value(ks.to_string(), window, cx));
                                        }
                                        RockerActionTemplate::BuiltinCommand(idx) => {
                                            this.control_pages.gesture_edit_action_type = 2;
                                            bcmd_in.update(cx, |s, cx| s.set_value(idx.to_string(), window, cx));
                                            this.ui_flags.insert("gst_builtin_picker_open".into(), false);
                                        }
                                    }
                                    name_in.update(cx, |s, cx| s.set_value(name_fill.clone(), window, cx));
                                    this.ui_strings.insert("gst_auto_filled_name".into(), name_fill.clone());
                                    desc_in.update(cx, |s, cx| s.set_value(desc_fill.clone(), window, cx));
                                    cx.notify();
                                }))
                                .when(sub_badge.is_none(), |r| {
                                    r.child(lucide_svg("sparkles", 11.5).text_color(if is_sel { pal.accent_text } else { pal.text_muted }))
                                })
                                .child(
                                    div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_sel { pal.accent_text } else { pal.text_primary })
                                        .child(label_txt),
                                )
                                .when_some(sub_badge, |r, ks_str| r.child(mono_pill(ltr_isolate(ks_str), pal)))
                        }))),
                )
            })
            .into_any_element()
    }

    /// 焦点 ① · 模式 D：「手动微调」起始按键、屏幕边缘、方向拼接与原始编码微调
    #[allow(clippy::too_many_arguments)]
    fn render_trigger_manual_stage(
        &self,
        inp: &GestureEditorInputs,
        cur_edge: Option<&'static str>,
        cur_btn: &'static str,
        cur_mods: &[&'static str],
        cur_track: &str,
        cur_suffix: Option<&'static str>,
        has_dir_track: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let track_segs = direction_track_arrows(cur_track);
        let btn_chips: [(&'static str, String); 5] = [
            ("right", i18n::tr_zh_str("右键")), ("middle", i18n::tr_zh_str("中键")),
            ("x1", i18n::tr_zh_str("侧键X1")), ("x2", i18n::tr_zh_str("侧键X2")),
            ("left", i18n::tr_zh_str("左键")),
        ];
        let edge_chips: [(Option<&'static str>, String); 5] = [
            (None, i18n::tr_zh_str("无边缘")), (Some("top"), i18n::tr_zh_str("上边缘")),
            (Some("bottom"), i18n::tr_zh_str("下边缘")), (Some("left"), i18n::tr_zh_str("左边缘")),
            (Some("right"), i18n::tr_zh_str("右边缘")),
        ];
        let dir_chips: [(&'static str, String); 11] = [
            ("U", i18n::tr_zh_str("↑ 上")), ("D", i18n::tr_zh_str("↓ 下")),
            ("L", i18n::tr_zh_str("← 左")), ("R", i18n::tr_zh_str("→ 右")),
            ("UL", i18n::tr_zh_str("↖ 左上")), ("UR", i18n::tr_zh_str("↗ 右上")),
            ("DL", i18n::tr_zh_str("↙ 左下")), ("DR", i18n::tr_zh_str("↘ 右下")),
            ("WheelUp", i18n::tr_zh_str("滚轮上")), ("WheelDown", i18n::tr_zh_str("滚轮下")),
            ("Click", i18n::tr_zh_str("单击")),
        ];
        let trigger_presets: [(&'static str, String); 6] = [
            ("TopEdge+WheelUp", i18n::tr_zh_str("上边缘滚轮上")),
            ("TopEdge+WheelDown", i18n::tr_zh_str("上边缘滚轮下")),
            ("LeftEdge+WheelUp", i18n::tr_zh_str("左边缘滚轮上")),
            ("LeftEdge+WheelDown", i18n::tr_zh_str("左边缘滚轮下")),
            ("TopEdge+Middle+Click", i18n::tr_zh_str("上边缘中键单击")),
            ("Middle+Click", i18n::tr_zh_str("中键单击")),
        ];
        let (c1, c2, c_pop, c_clr, c_pre) = (
            inp.code.clone(), inp.code.clone(), inp.code.clone(), inp.code.clone(), inp.code.clone(),
        );
        let cur_code_raw = inp.code.read(cx).value().trim().to_string();
        let extras_open = self
            .ui_flags
            .get("gst_manual_extras_open")
            .copied()
            .unwrap_or(DEFAULT_MANUAL_EXTRAS_OPEN);

        v_flex().w_full().gap(px(10.0))
            .child(
                h_dir().gap(px(5.0)).flex_wrap().items_center()
                    .child(editor_caption(i18n::t_or("", "起始按键：", "Button:"), pal.text_muted))
                    .children(btn_chips.iter().map(|(bid, blbl)| {
                        let (cin, b) = (c1.clone(), *bid);
                        selectable_chip(SharedString::from(format!("gst-pfx-b-{bid}")), blbl.clone(), cur_btn == *bid, pal)
                            .on_click(cx.listener(move |_, _, window, cx| {
                                let next = set_gesture_code_prefix(&cin.read(cx).value(), None, Some(b), None);
                                cin.update(cx, |s, cx| s.set_value(next, window, cx));
                                cx.notify();
                            }))
                    }))
                    .child(div().w(px(1.0)).h(px(14.0)).mx(px(2.0)).bg(pal.divider))
                    .children(["Ctrl", "Alt", "Shift"].into_iter().map(|m| {
                        let cin = c1.clone();
                        selectable_chip(SharedString::from(format!("gst-pfx-m-{m}")), m, cur_mods.contains(&m), pal)
                            .on_click(cx.listener(move |_, _, window, cx| {
                                let next = set_gesture_code_prefix(&cin.read(cx).value(), None, None, Some(m));
                                cin.update(cx, |s, cx| s.set_value(next, window, cx));
                                cx.notify();
                            }))
                    })),
            )
            .child(
                h_dir().gap(px(5.0)).flex_wrap().items_center()
                    .child(editor_caption(i18n::t_or("", "屏幕边缘：", "Screen Edge:"), pal.text_muted))
                    .children(edge_chips.iter().enumerate().map(|(ei, (eopt, elbl))| {
                        let (cin, eo) = (c1.clone(), *eopt);
                        selectable_chip(SharedString::from(format!("gst-pfx-e-{ei}")), elbl.clone(), cur_edge == *eopt, pal)
                            .on_click(cx.listener(move |_, _, window, cx| {
                                let next = set_gesture_code_prefix(&cin.read(cx).value(), Some(eo), None, None);
                                cin.update(cx, |s, cx| s.set_value(next, window, cx));
                                cx.notify();
                            }))
                    })),
            )
            .child(
                h_dir().gap(px(5.0)).flex_wrap().items_center()
                    .children(dir_chips.iter().map(|(tok, lbl)| {
                        let (cin, t) = (c2.clone(), *tok);
                        std_button(SharedString::from(format!("gst-dir-{tok}")), lbl.clone(), BTN_H_COMPACT)
                            .outline()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                match append_gesture_direction(&cin.read(cx).value(), t) {
                                    Ok(next) => cin.update(cx, |s, cx| s.set_value(next, window, cx)),
                                    Err(reason) => this.toast_text = Some((reason.into(), true)),
                                }
                                cx.notify();
                            }))
                    }))
                    .child(
                        std_button("gst-dir-pop", i18n::tr_zh_str("退格"), BTN_H_COMPACT)
                            .outline().icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(move |_, _, window, cx| {
                                let next = pop_gesture_direction(&c_pop.read(cx).value());
                                c_pop.update(cx, |s, cx| s.set_value(next, window, cx));
                                cx.notify();
                            })),
                    )
                    .child(
                        std_button("gst-dir-clear", i18n::tr_zh_str("清空"), BTN_H_COMPACT).ghost()
                            .on_click(cx.listener(move |_, _, window, cx| {
                                c_clr.update(cx, |s, cx| s.set_value("", window, cx));
                                cx.notify();
                            })),
                    ),
            )
            .when(has_dir_track, |col| {
                col.child(
                    v_flex().w_full().gap(px(5.0))
                        .child(editor_caption(i18n::t_or("", "末端按键/滚轮：", "End Button / Wheel:"), pal.text_muted))
                        .child(self.render_stroke_suffix_pills(&inp.code, has_dir_track, cur_btn, cur_suffix, false, pal, cx)),
                )
            })
            // 常用边缘预设与原始编码：默认收拢为轻量折叠条，保持手动微调首屏主次分明
            .child(flat_divider(pal))
            .child(
                v_flex().w_full().gap(px(8.0))
                    .child(
                        h_dir().id("gst-manual-extras-toggle")
                            .w_full().px(px(6.0)).py(px(4.0)).rounded(px(R_CONTROL)).cursor_pointer()
                            .items_center().justify_between().gap(px(8.0))
                            .hover(move |s| s.bg(pal.wash))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let cur = this.ui_flags.get("gst_manual_extras_open").copied().unwrap_or(DEFAULT_MANUAL_EXTRAS_OPEN);
                                this.ui_flags.insert("gst_manual_extras_open".into(), !cur);
                                cx.notify();
                            }))
                            .child(
                                h_dir().gap(px(6.0)).items_center()
                                    .child(lucide_svg(if extras_open { "chevron-down" } else { icon_chevron_forward() }, 13.0).text_color(pal.text_muted))
                                    .child(editor_caption(i18n::t_or("", "常用边缘预设与原始编码", "Edge Presets & Raw Code"), pal.text_secondary)),
                            )
                            .child(
                                h_dir().gap(px(6.0)).items_center().flex_shrink_0()
                                    .when(!cur_code_raw.is_empty(), |r| r.child(mono_pill(ltr_isolate(&cur_code_raw), pal)))
                                    .when(!track_segs.is_empty(), |r| {
                                        r.child(micro_tag(i18n::tr_zh_fmt_str("{{count}}/8 段", &[("count", &track_segs.len().to_string())]), false, pal))
                                    })
                                    .child(editor_caption(
                                        if extras_open { i18n::t_or("", "收起", "Collapse") } else { i18n::t_or("", "展开编辑", "Expand") },
                                        pal.text_muted,
                                    )),
                            ),
                    )
                    .when(extras_open, |box_c| {
                        box_c
                            .child(
                                h_dir().gap(px(5.0)).flex_wrap().items_center()
                                    .child(editor_caption(i18n::tr_zh_str("常用边缘预设："), pal.text_muted))
                                    .children(trigger_presets.iter().enumerate().map(|(pi, (pcode, plbl))| {
                                        let (cin, pc) = (c_pre.clone(), (*pcode).to_string());
                                        std_button(SharedString::from(format!("gst-tpre-{pi}")), plbl.clone(), BTN_H_COMPACT).ghost()
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                cin.update(cx, |s, cx| s.set_value(pc.clone(), window, cx));
                                                cx.notify();
                                            }))
                                    })),
                            )
                            .child(
                                h_dir().gap(px(8.0)).items_center()
                                    .child(editor_caption(i18n::tr_zh_str("原始编码："), pal.text_muted))
                                    .child(div().flex_1().min_w_0().child(t3k_input(&inp.code, BTN_H_STANDARD).cleanable(true))),
                            )
                    }),
            )
            .into_any_element()
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2.2 焦点 ②：「2. 执行动作」极简动作卡片（单行 7 图标标签栏 + 精简动作面板）
    // ═══════════════════════════════════════════════════════════════════════════
    fn render_gesture_action_card(
        &mut self,
        inp: &GestureEditorInputs,
        is_narrow: bool,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let cur_atype = self.control_pages.gesture_edit_action_type;
        let action_tabs: [(i64, &'static str, String); 7] = [
            (2, "sparkles", i18n::tr_zh_str("内置功能")),
            (0, "keyboard", i18n::t_or_str("", "快捷键", "Shortcut")),
            (6, "type", i18n::t_or_str("", "键入文本", "Type Text")),
            (3, "app-window", i18n::tr_zh_str("启动应用")),
            (4, "terminal", i18n::tr_zh_str("终端命令")),
            (1, "code", i18n::tr_zh_str("Lua 脚本")),
            (5, "ban", i18n::t_or_str("", "禁用", "Disable")),
        ];
        let cur_bcmd_id = inp.builtin_cmd.read(cx).value().trim().parse::<i64>().unwrap_or(-1);

        let action_body: AnyElement = match cur_atype {
            2 => self.render_gesture_builtin_command_panel(inp, cur_bcmd_id, is_narrow, pal, window, cx).into_any_element(),
            0 => self.render_action_hotkey_panel(inp, pal, cx),
            6 => v_flex().w_full().child(t3k_textarea(&inp.send_text)).into_any_element(),
            3 => self.render_action_program_panel(inp, is_narrow, pal, cx),
            4 => self.render_action_shell_panel(inp, pal, cx),
            1 => self.render_action_lua_panel(inp, pal, cx),
            5 => h_dir().w_full().px(px(12.0)).py(px(10.0)).rounded(px(R_CONTROL))
                .bg(pal.surface_elevated).border_1().border_color(pal.border_hairline)
                .gap(px(9.0)).items_center()
                .child(lucide_svg("ban", 14.5).text_color(pal.text_muted))
                .child(
                    div().flex_1().min_w_0().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM)
                        .line_height(spx(LH_CAPTION)).text_color(pal.text_secondary)
                        .child(i18n::tr_zh_str("在当前应用配置下触发此手势时静默忽略，彻底屏蔽全局默认同名手势且不误弹右键菜单")),
                )
                .into_any_element(),
            _ => div().into_any_element(),
        };

        // 均衡分组网格排布：常规宽下 4+3 语义两行（高频核心 4 项 / 进阶控制 3 项），窄屏 2 列，彻底杜绝 5+2 孤行
        let action_rows: Vec<&[(i64, &'static str, String)]> = if is_narrow {
            action_tabs.chunks(2).collect()
        } else {
            vec![&action_tabs[..4], &action_tabs[4..]]
        };

        editor_card(pal.border_hairline, pal)
            .gap(px(12.0))
            .child(
                div().text_size(fpx(TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_primary)
                    .child(i18n::t_or("", "2. 执行动作", "2. Action")),
            )
            .child(
                v_flex().w_full().p(px(4.0)).rounded(px(9.5)).bg(pal.control_track).gap(px(4.0))
                    .children(action_rows.into_iter().map(|row_items| {
                        h_dir().w_full().gap(px(4.0)).items_center()
                            .children(row_items.iter().map(|(tid, icon_name, label)| {
                                let tid = *tid;
                                let active = cur_atype == tid;
                                let tip_lbl = label.clone();
                                h_dir().id(SharedString::from(format!("gst-at-{tid}")))
                                    .flex_1().min_w_0()
                                    .h(px(31.0)).px(px(8.0)).rounded(px(7.0)).gap(px(5.0))
                                    .items_center().justify_center().cursor_pointer().border_1()
                                    .border_color(if active { pal.border_subtle } else { hsla(0.0, 0.0, 0.0, 0.0) })
                                    .bg(if active { pal.surface_elevated } else { hsla(0.0, 0.0, 0.0, 0.0) })
                                    .when(active, |el| el.shadow(crate::ui_primitives::pill_shadows(pal.dark)))
                                    .hover(move |s| if active { s } else { s.bg(pal.wash) })
                                    .tooltip(move |w, cx| Tooltip::new(tip_lbl.clone()).build(w, cx))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.control_pages.gesture_edit_action_type = tid;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg(icon_name, 13.0).flex_shrink_0().text_color(if active { pal.accent_text } else { pal.text_muted }))
                                    .child(
                                        div().min_w_0().truncate().text_size(fpx(TYPE_CAPTION))
                                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                            .text_color(if active { pal.accent_text } else { pal.text_secondary })
                                            .child(label.clone()),
                                    )
                            }))
                    })),
            )
            .child(action_body)
    }

    /// 焦点 ② · 内置功能 Command-K 风格选择器（默认收起 1 行动作槽，展开 2 列宽卡，点选即自动收起并智能回填名称）
    fn render_gesture_builtin_command_panel(
        &mut self,
        inp: &GestureEditorInputs,
        selected_idx: i64,
        is_narrow: bool,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let total_active = Self::active_builtin_command_count();
        let search_inp = self.get_or_create_input(
            "gst-bcmd-search",
            &i18n::tr_zh_str("搜索内置功能（如 截图 / 锁屏 / 音量 / 下一曲 / 分屏）..."),
            window,
            cx,
        );
        let query = search_inp.read(cx).value().to_string();
        let cur_group_str = self.ui_strings.get("gst_bcmd_group").cloned().unwrap_or_else(|| "all".into());
        let is_picker_open = self
            .ui_flags.get("gst_builtin_picker_open").copied().unwrap_or(DEFAULT_BUILTIN_PICKER_OPEN)
            || !query.trim().is_empty();

        let selected_spec = if selected_idx == EXTRA_BUILTIN_CMD_OCR_SILENT_COPY.index as i64 {
            BUILTIN_COMMANDS.get(selected_idx as usize).or(Some(&EXTRA_BUILTIN_CMD_OCR_SILENT_COPY))
        } else if selected_idx >= 0 {
            BUILTIN_COMMANDS.get(selected_idx as usize)
        } else {
            None
        };
        let selected_label = (0..=MAX_BUILTIN_COMMAND_ID).contains(&selected_idx).then(|| builtin_command_label(selected_idx));
        let selected_icon = if selected_idx >= 0 { Self::builtin_command_icon(selected_idx as usize) } else { "sparkles" };
        let selected_group_label = if selected_idx >= 0 && is_capture_ocr_builtin_cmd(selected_idx as usize) {
            i18n::tr_zh_str("截图与识字")
        } else {
            selected_spec
                .map(|c| i18n::t_or_str("", c.group.label(true), c.group.label(false)))
                .unwrap_or_else(|| i18n::tr_zh_str("内置功能"))
        };

        let search_inp_toggle = search_inp.clone();
        let mut panel = v_flex().w_full().gap(px(8.0)).child(
            // 收起态唯一 1 行精致动作槽（整行点击即可切换展开/收起；收起时顺手清搜索框防无法折叠）
            h_dir().id("gst-builtin-slot")
                .w_full().px(px(12.0)).py(px(9.0)).rounded(px(R_CONTROL))
                .bg(pal.surface_elevated).border_1()
                .border_color(if is_picker_open { pal.accent_border } else { pal.border_subtle })
                .items_center().justify_between().gap(px(10.0)).cursor_pointer()
                .hover(move |s| s.border_color(pal.accent_border))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let next = !is_picker_open;
                    if !next {
                        search_inp_toggle.update(cx, |s, cx| s.set_value("", window, cx));
                    }
                    this.ui_flags.insert("gst_builtin_picker_open".into(), next);
                    this.ui_flags.insert("gst_bcmd_picker_open".into(), next);
                    cx.notify();
                }))
                .child(
                    h_dir().flex_1().min_w_0().gap(px(9.0)).items_center()
                        .child(
                            div().size(px(28.0)).flex_shrink_0().rounded(px(7.0))
                                .bg(pal.accent_soft).border_1().border_color(pal.accent_border)
                                .flex().items_center().justify_center()
                                .child(lucide_svg(selected_icon, 14.5).text_color(pal.accent_text)),
                        )
                        .child(
                            h_dir().flex_1().min_w_0().gap(px(6.0)).items_center().flex_wrap()
                                .child(
                                    div().text_size(fpx(TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_primary)
                                        .child(selected_label.clone().unwrap_or_else(|| i18n::tr_zh_str("请选择要执行的内置功能"))),
                                )
                                .when(selected_label.is_some(), |r| {
                                    r.child(editor_caption(format!("· {selected_group_label}"), pal.text_muted))
                                }),
                        ),
                )
                .child(
                    h_dir().flex_shrink_0().gap(px(4.0)).items_center()
                        .px(px(8.0)).h(px(26.0)).rounded(px(R_CHIP + 2.0))
                        .bg(if is_picker_open { pal.accent_soft } else { pal.control_track })
                        .child(editor_caption(
                            if is_picker_open { i18n::t_or("", "收起", "Collapse") } else { i18n::t_or("", "更换功能", "Change") },
                            if is_picker_open { pal.accent_text } else { pal.text_secondary },
                        ))
                        .child(
                            lucide_svg(if is_picker_open { "chevron-up" } else { "chevron-down" }, 12.5)
                                .text_color(if is_picker_open { pal.accent_text } else { pal.text_muted }),
                        ),
                ),
        );

        if is_picker_open {
            let group_opt = match cur_group_str.as_str() {
                "window" => Some(BuiltinCmdGroup::Window),
                "window_kit" => Some(BuiltinCmdGroup::WindowKit),
                "tools" => Some(BuiltinCmdGroup::Tools),
                "media" => Some(BuiltinCmdGroup::Media),
                "system" => Some(BuiltinCmdGroup::System),
                _ => None,
            };
            let mut filtered = filter_builtin_commands(&query, group_opt);
            if cur_group_str == "capture_ocr" {
                filtered.retain(|c| is_capture_ocr_builtin_cmd(c.index));
            }
            if matches_extra_ocr_silent_copy(&query, &cur_group_str) {
                if let Some(pos) = filtered.iter().position(|c| c.index == 53) {
                    filtered.insert(pos + 1, &EXTRA_BUILTIN_CMD_OCR_SILENT_COPY);
                } else {
                    filtered.push(&EXTRA_BUILTIN_CMD_OCR_SILENT_COPY);
                }
            }
            let group_tabs: [(&'static str, String); 7] = [
                ("all", i18n::tr_zh_fmt_str("全部 ({{count}})", &[("count", &total_active.to_string())])),
                ("capture_ocr", i18n::tr_zh_str("截图与识字")),
                ("window", i18n::tr_zh_str("窗口与标签")),
                ("window_kit", i18n::tr_zh_str("窗口管理")),
                ("tools", i18n::tr_zh_str("效率工具")),
                ("media", i18n::tr_zh_str("媒体音量")),
                ("system", i18n::tr_zh_str("系统桌面")),
            ];
            let show_grouped = cur_group_str == "all" && query.trim().is_empty();
            let sections: Vec<(String, &'static str, Vec<&'static tools3000_settings_model::BuiltinCmdSpec>)> =
                if show_grouped {
                    let mut out = Vec::new();
                    let cap_items: Vec<_> = filtered.iter().copied().filter(|c| is_capture_ocr_builtin_cmd(c.index)).collect();
                    if !cap_items.is_empty() {
                        out.push((i18n::tr_zh_str("截图与识字"), "scan-text", cap_items));
                    }
                    for g in BUILTIN_CMD_GROUP_ORDER {
                        let items: Vec<_> = filtered.iter().copied().filter(|c| c.group == *g && !is_capture_ocr_builtin_cmd(c.index)).collect();
                        if !items.is_empty() {
                            out.push((i18n::t_or_str("", g.label(true), g.label(false)), Self::builtin_command_group_icon(*g), items));
                        }
                    }
                    out
                } else {
                    vec![(String::new(), "", filtered.clone())]
                };

            let cols_per_row: usize = if is_narrow { 1 } else { 2 };
            let mut grid_blocks: Vec<AnyElement> = Vec::new();
            for (sec_title, sec_icon, items) in sections {
                let mut sec_col = v_flex().w_full().flex_shrink_0().gap(px(5.0));
                if !sec_title.is_empty() {
                    sec_col = sec_col.child(
                        h_dir().flex_shrink_0().px(px(2.0)).pt(px(3.0)).gap(px(5.0)).items_center()
                            .child(lucide_svg(sec_icon, 12.0).text_color(pal.text_muted))
                            .child(
                                div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(format!("{sec_title} ({})", items.len())),
                            ),
                    );
                }
                for chunk in items.chunks(cols_per_row) {
                    let mut row = h_dir().w_full().flex_shrink_0().gap(px(6.0)).items_center();
                    for &cmd in chunk {
                        let cid = cmd.index;
                        let clbl = builtin_command_label(cid as i64);
                        let clbl_clk = clbl.clone();
                        let active = selected_idx == cid as i64;
                        let (cmd_in, name_in, desc_in, s_clear) = (
                            inp.builtin_cmd.clone(), inp.name.clone(), inp.desc.clone(), search_inp.clone(),
                        );
                        let prev_lbl = selected_label.clone();

                        row = row.child(
                            h_dir().id(SharedString::from(format!("gst-bcmd-{cid}")))
                                .flex_1().min_w_0().min_h(px(36.0)).px(px(10.0)).py(px(6.0)).rounded(px(8.0))
                                .border_1().border_color(if active { pal.accent_border } else { pal.border_hairline })
                                .bg(if active { pal.accent_soft } else { pal.surface_bg })
                                .hover(move |s| s.bg(if active { pal.accent_soft } else { pal.wash }))
                                .items_center().justify_between().gap(px(7.0)).cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cmd_in.update(cx, |s, cx| s.set_value(cid.to_string(), window, cx));
                                    let cur_name_val = name_in.read(cx).value().to_string();
                                    let last_auto = this.ui_strings.get("gst_auto_filled_name").map(String::as_str).unwrap_or("");
                                    if should_auto_fill_gesture_name(&cur_name_val, last_auto, prev_lbl.as_deref()) {
                                        name_in.update(cx, |s, cx| s.set_value(clbl_clk.clone(), window, cx));
                                        this.ui_strings.insert("gst_auto_filled_name".into(), clbl_clk.clone());
                                    }
                                    if cid as i64 != selected_idx {
                                        desc_in.update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                    s_clear.update(cx, |s, cx| s.set_value("", window, cx));
                                    this.ui_flags.insert("gst_builtin_picker_open".into(), false);
                                    this.ui_flags.insert("gst_bcmd_picker_open".into(), false);
                                    cx.notify();
                                }))
                                .child(
                                    h_dir().flex_1().min_w_0().gap(px(7.0)).items_center()
                                        .child(lucide_svg(Self::builtin_command_icon(cid), 13.5).flex_shrink_0().text_color(if active { pal.accent_text } else { pal.text_muted }))
                                        .child(
                                            div().flex_1().min_w_0().whitespace_normal().text_start_dir()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                .text_color(if active { pal.accent_text } else { pal.text_primary })
                                                .child(clbl),
                                        ),
                                )
                                .when(active, |r| r.child(lucide_svg("check", 13.0).flex_shrink_0().text_color(pal.accent_text))),
                        );
                    }
                    for _ in chunk.len()..cols_per_row {
                        row = row.child(div().flex_1().min_w_0());
                    }
                    sec_col = sec_col.child(row);
                }
                grid_blocks.push(sec_col.into_any_element());
            }

            panel = panel.child(
                v_flex().w_full().p(px(10.0)).rounded(px(10.0)).bg(pal.surface_elevated)
                    .border_1().border_color(pal.border_subtle).gap(px(8.0))
                    .child(t3k_input(&search_inp, BTN_H_STANDARD).cleanable(true))
                    .child(h_dir().w_full().flex_wrap().gap(px(5.0)).children(group_tabs.into_iter().map(|(gid, glbl)| {
                        let next_g = gid.to_string();
                        selectable_chip(SharedString::from(format!("gst-bg-{gid}")), glbl, cur_group_str == gid, pal)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui_strings.insert("gst_bcmd_group".into(), next_g.clone());
                                cx.notify();
                            }))
                    })))
                    .child(if filtered.is_empty() {
                        div().py(px(14.0)).text_center()
                            .child(editor_caption(i18n::tr_zh_str("未匹配到内置功能，请尝试其他中文、英文或拼音关键词"), pal.text_muted))
                            .into_any_element()
                    } else {
                        v_flex().w_full().gap(px(8.0)).children(grid_blocks).into_any_element()
                    }),
            );
        }

        // #39 分屏布局 / #40 工作区 / #55 动作流联动参数区
        if matches!(selected_idx, 39 | 40 | 55) {
            let cur_param = inp.builtin_param.read(cx).value().trim().to_string();
            let param_inp = inp.builtin_param.clone();
            let (title_txt, empty_txt, items): (String, Option<String>, Vec<(String, String)>) = match selected_idx {
                39 => (
                    i18n::tr_zh_str("选择要应用的目标分屏布局"),
                    Some(i18n::tr_zh_str("尚未加载到分屏布局，请先在「窗口管理」页配置")),
                    self.domains.get("window_manager").and_then(extract_snap_layouts_array).map(|arr| {
                        arr.iter().filter_map(|l| {
                            let id = l.get("id").and_then(Value::as_str)?.trim();
                            if id.is_empty() || id == "template_none" { return None; }
                            Some((id.to_string(), l.get("name").and_then(Value::as_str).unwrap_or(id).to_string()))
                        }).collect()
                    }).unwrap_or_default(),
                ),
                40 => (
                    i18n::tr_zh_str("选择要启动的目标工作区"),
                    Some(i18n::tr_zh_str("当前暂无已保存的工作区，请先在「窗口管理 -> Workspaces」中创建或捕获")),
                    self.domains.get("window_manager")
                        .and_then(|d| d.pointer("/settings/workspaces/items").or_else(|| d.pointer("/settings/workspaces/list")))
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter().filter_map(|w| {
                                let id = w.get("id").and_then(Value::as_str)?.trim();
                                if id.is_empty() { return None; }
                                let name = w.get("name").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| i18n::tr_zh_str("未命名工作区"));
                                Some((id.to_string(), name))
                            }).collect()
                        }).unwrap_or_default(),
                ),
                _ => (
                    i18n::t_or_str("", "选择要执行的动作流（或直接在下方输入动作流 ID）", "Select a workflow to execute (or enter a workflow ID below)"),
                    None,
                    if !self.workflows_catalog.is_empty() {
                        self.workflows_catalog.iter().filter_map(|wf| {
                            let id = wf.get("id").and_then(Value::as_str)?.trim();
                            if id.is_empty() { return None; }
                            let name = wf.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or(id).to_string();
                            Some((id.to_string(), name))
                        }).collect()
                    } else {
                        super::builtin_commands::FALLBACK_WORKFLOW_PRESETS.iter()
                            .map(|(id, zh, en)| ((*id).to_string(), i18n::t_or_str("", zh, en)))
                            .collect()
                    },
                ),
            };
            panel = panel
                .child(
                    v_flex().w_full().p(px(10.0)).rounded(px(R_CONTROL)).bg(pal.surface_elevated)
                        .border_1().border_color(pal.border_hairline).gap(px(6.0))
                        .child(div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child(title_txt))
                        .child(if items.is_empty() {
                            editor_caption(empty_txt.unwrap_or_default(), pal.text_muted).into_any_element()
                        } else {
                            h_dir().gap(px(5.0)).flex_wrap().children(items.into_iter().enumerate().map(|(ii, (iid, iname))| {
                                let pi = param_inp.clone();
                                selectable_chip(SharedString::from(format!("gst-bparam-{selected_idx}-{ii}")), iname, cur_param == iid, pal)
                                    .on_click(cx.listener(move |_, _, window, cx| {
                                        pi.update(cx, |s, cx| s.set_value(iid.clone(), window, cx));
                                        cx.notify();
                                    }))
                            })).into_any_element()
                        }),
                )
                .child(div().w_full().min_w_0().child(t3k_input(&inp.builtin_param, BTN_H_STANDARD).cleanable(true)));
        }

        panel
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2.3 焦点 ③（默认静默折叠）：「名称、备注与高级选项」
    // ═══════════════════════════════════════════════════════════════════════════
    fn render_gesture_meta_adv_card(
        &self,
        inp: &GestureEditorInputs,
        is_narrow: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let meta_adv_open = self.ui_flags.get("gst_meta_adv_open").copied().unwrap_or(DEFAULT_META_ADV_OPEN);
        let active_adv_count = usize::from(self.control_pages.gesture_edit_instant) + usize::from(self.control_pages.gesture_edit_silent);
        let cur_bcmd_id = inp.builtin_cmd.read(cx).value().trim().parse::<i64>().unwrap_or(-1);
        let effective_name = resolve_effective_action_display_name(
            &inp.name.read(cx).value(),
            self.control_pages.gesture_edit_action_type,
            cur_bcmd_id,
            &inp.keystroke.read(cx).value(),
            &inp.prog_path.read(cx).value(),
            self.ui_strings.get("gst_edit_shell_type").map(String::as_str).unwrap_or("powershell"),
            &inp.shell_cmd.read(cx).value(),
            &inp.send_text.read(cx).value(),
        );
        let summary_text = build_meta_adv_summary(
            &effective_name,
            !inp.desc.read(cx).value().trim().is_empty(),
            active_adv_count,
        );

        v_flex().w_full().flex_shrink_0().rounded(px(R_CARD)).bg(pal.surface_bg)
            .border_1().border_color(pal.border_hairline).overflow_hidden()
            .child(
                h_dir().id("gst-meta-adv-toggle")
                    .w_full().px(px(14.0)).py(px(10.0)).cursor_pointer()
                    .items_center().justify_between().gap(px(10.0))
                    .hover(move |s| s.bg(pal.wash))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = !this.ui_flags.get("gst_meta_adv_open").copied().unwrap_or(DEFAULT_META_ADV_OPEN);
                        this.ui_flags.insert("gst_meta_adv_open".into(), next);
                        cx.notify();
                    }))
                    .child(
                        h_dir().flex_shrink_0().gap(px(6.0)).items_center()
                            .child(lucide_svg(if meta_adv_open { "chevron-down" } else { icon_chevron_forward() }, 13.5).text_color(pal.text_muted))
                            .child(
                                div().text_size(fpx(TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_primary)
                                    .child(i18n::t_or("", "名称、备注与高级选项", "Name, Note & Advanced Options")),
                            ),
                    )
                    .when(!summary_text.is_empty(), |r| {
                        r.child(
                            div().flex_1().min_w_0().text_end_dir().truncate()
                                .text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted)
                                .child(summary_text),
                        )
                    }),
            )
            .when(meta_adv_open, |box_c| {
                box_c.child(flat_divider(pal)).child(
                    v_flex().w_full().p(px(14.0)).gap(px(12.0))
                        .child(
                            div().flex().when(is_narrow, |d| d.flex_col()).when(!is_narrow, |d| d.flex_row_dir()).gap(px(10.0))
                                .child(
                                    v_flex().flex_1().min_w_0().gap(px(4.0))
                                        .child(editor_caption(i18n::tr_zh_str("动作名称"), pal.text_secondary))
                                        .child(t3k_input(&inp.name, BTN_H_STANDARD).cleanable(true)),
                                )
                                .child(
                                    v_flex().flex_1().min_w_0().gap(px(4.0))
                                        .child(editor_caption(i18n::tr_zh_str("备注说明（可选）"), pal.text_secondary))
                                        .child(t3k_input(&inp.desc, BTN_H_STANDARD).cleanable(true)),
                                ),
                        )
                        .child(flat_divider(pal))
                        .child(
                            h_dir().items_center().justify_between().gap(px(12.0))
                                .child(
                                    v_flex().flex_1().min_w_0().gap(px(2.0))
                                        .child(
                                            h_dir().gap(px(6.0)).items_center()
                                                .child(lucide_svg("zap", 13.5).text_color(pal.warning))
                                                .child(div().text_size(fpx(TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_primary).child(i18n::tr_zh_str("即时触发（不松手立即生效）"))),
                                        )
                                        .child(editor_caption(i18n::tr_zh_str("划完轨迹瞬间即执行，适合音量调节、连续切歌或快速切窗；开启后请避免与更长手势重叠"), pal.text_muted)),
                                )
                                .child(Switch::new("gst-ed-instant").checked(self.control_pages.gesture_edit_instant).on_change(cx.listener(|this, v, _, cx| {
                                    this.control_pages.gesture_edit_instant = *v;
                                    cx.notify();
                                }))),
                        )
                        .child(flat_divider(pal))
                        .child(
                            h_dir().items_center().justify_between().gap(px(12.0))
                                .child(
                                    v_flex().flex_1().min_w_0().gap(px(2.0))
                                        .child(
                                            h_dir().gap(px(6.0)).items_center()
                                                .child(lucide_svg("volume-x", 13.5).text_color(pal.text_muted))
                                                .child(div().text_size(fpx(TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_primary).child(i18n::tr_zh_str("静默执行不弹提示"))),
                                        )
                                        .child(editor_caption(i18n::tr_zh_str("触发该手势时不显示屏幕中央的动作名称气泡，保持专注零打扰"), pal.text_muted)),
                                )
                                .child(Switch::new("gst-ed-silent").checked(self.control_pages.gesture_edit_silent).on_change(cx.listener(|this, v, _, cx| {
                                    this.control_pages.gesture_edit_silent = *v;
                                    cx.notify();
                                }))),
                        ),
                )
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2.4 编辑器输入预热与新建 / 编辑生命周期入口
    // ═══════════════════════════════════════════════════════════════════════════

    /// 确保手势编辑器全部 14 个输入控件已初始化
    pub(super) fn ensure_gesture_editor_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.acquire_gesture_editor_inputs(window, cx);
    }

    /// 打开「新建手势」居中弹窗并清空全部编辑器草稿字段
    pub(super) fn open_new_gesture_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_new_gesture_editor_with_code(None, "", window, cx);
    }

    /// 打开「新建手势」居中弹窗，支持指定目标配置集与预填轨迹编码
    pub(super) fn open_new_gesture_editor_with_code(
        &mut self,
        target_profile: Option<String>,
        preset_code: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(prof) = target_profile {
            let trimmed = prof.trim();
            if !trimmed.is_empty() {
                self.control_pages.gesture_active_profile_name = trimmed.to_string();
            }
        }
        let inp = self.acquire_gesture_editor_inputs(window, cx);
        for field in [
            &inp.code, &inp.name, &inp.desc, &inp.keystroke, &inp.builtin_param,
            &inp.prog_path, &inp.prog_args, &inp.match_cmd, &inp.match_title, &inp.shell_dir,
        ] {
            field.update(cx, |s, cx| s.set_value("", window, cx));
        }
        for area in [&inp.shell_cmd, &inp.lua, &inp.send_text] {
            area.update(cx, |s, cx| s.set_value("", window, cx));
        }
        if let Some(search_inp) = self.inputs.text_inputs.get("gst-bcmd-search").cloned() {
            search_inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        let trimmed_preset = preset_code.trim();
        if !trimmed_preset.is_empty() {
            inp.code.update(cx, |s, cx| s.set_value(trimmed_preset.to_string(), window, cx));
        }
        inp.builtin_cmd.update(cx, |s, cx| s.set_value("10", window, cx));

        let init_mode = detect_trigger_mode_from_code(trimmed_preset);
        self.control_pages.gesture_editing_idx = None;
        self.control_pages.gesture_edit_action_type = 2;
        self.control_pages.gesture_edit_instant = false;
        self.control_pages.gesture_edit_silent = false;
        self.ui_strings.insert("gst_trigger_mode".into(), init_mode.as_str().into());
        if init_mode == GestureTriggerMode::Shape {
            self.control_pages.gesture_shapes_state.library_open = true;
        }
        self.ui_strings.insert("gst_auto_filled_name".into(), String::new());
        self.ui_flags.insert("gst_screen_recording".into(), false);
        self.ui_flags.insert("gst_manual_tweak_open".into(), false);
        self.ui_flags.insert("gst_manual_extras_open".into(), DEFAULT_MANUAL_EXTRAS_OPEN);
        self.ui_flags.insert("gst_suffix_bar_open".into(), DEFAULT_SUFFIX_BAR_OPEN);
        self.ui_flags.insert("gst_meta_adv_open".into(), DEFAULT_META_ADV_OPEN);
        self.ui_flags.insert("gst_ed_adv_open".into(), false);
        self.ui_flags.insert("gst_builtin_picker_open".into(), DEFAULT_BUILTIN_PICKER_OPEN);
        self.ui_flags.insert("gst_bcmd_picker_open".into(), DEFAULT_BUILTIN_PICKER_OPEN);
        self.ui_strings.insert("gst_bcmd_group".into(), "all".into());
        self.ui_strings.insert("gst_edit_run_mode".into(), "always_new".into());
        self.ui_strings.insert("gst_edit_shell_type".into(), "powershell".into());
        self.ui_strings.insert("gst_edit_shell_style".into(), "keep_open".into());
        self.ui_strings.insert("gst_edit_shell_wdmode".into(), "context_window".into());
        self.ui_flags.insert("gst_edit_shell_wt".into(), false);
        self.ui_flags.insert("gst_edit_shell_admin".into(), false);
        self.ui_values.insert("gst_edit_lua_perms".into(), json!(DEFAULT_LUA_PERMISSIONS));
        self.control_pages.gesture_editor_open = true;
        if is_ipc_connected() {
            call_rpc_fire_and_forget("settings", "gesture.setRecordingMode", json!({ "recording": true }));
        }
        cx.notify();
    }

    /// 打开「编辑手势」居中弹窗并无损回填 7 类动作全部字段（自动匹配对应触发模式，默认低噪音折叠态）
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_edit_gesture_editor(
        &mut self,
        orig_idx: usize,
        code_edit: String,
        action_edit: Value,
        instant: bool,
        silent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inp = self.acquire_gesture_editor_inputs(window, cx);
        let init_mode = detect_trigger_mode_from_code(&code_edit);
        self.control_pages.gesture_editing_idx = Some(orig_idx);
        self.control_pages.gesture_editor_open = true;
        self.ui_strings.insert("gst_trigger_mode".into(), init_mode.as_str().into());
        if init_mode == GestureTriggerMode::Shape {
            self.control_pages.gesture_shapes_state.library_open = true;
        }
        self.ui_flags.insert("gst_screen_recording".into(), false);
        self.ui_flags.insert("gst_manual_tweak_open".into(), false);
        self.ui_flags.insert("gst_manual_extras_open".into(), DEFAULT_MANUAL_EXTRAS_OPEN);
        self.ui_flags.insert("gst_suffix_bar_open".into(), DEFAULT_SUFFIX_BAR_OPEN);
        self.ui_flags.insert("gst_meta_adv_open".into(), DEFAULT_META_ADV_OPEN);
        self.ui_flags.insert("gst_ed_adv_open".into(), false);
        self.ui_flags.insert("gst_builtin_picker_open".into(), DEFAULT_BUILTIN_PICKER_OPEN);
        self.ui_flags.insert("gst_bcmd_picker_open".into(), DEFAULT_BUILTIN_PICKER_OPEN);
        self.ui_strings.insert("gst_bcmd_group".into(), "all".into());
        if let Some(search_inp) = self.inputs.text_inputs.get("gst-bcmd-search").cloned() {
            search_inp.update(cx, |s, cx| s.set_value("", window, cx));
        }

        self.control_pages.gesture_edit_action_type = action_edit.get("type").and_then(Value::as_i64).unwrap_or(0);
        self.control_pages.gesture_edit_instant = instant;
        self.control_pages.gesture_edit_silent = silent;

        self.ui_strings.insert("gst_edit_run_mode".into(), action_edit.get("runMode").and_then(Value::as_str).unwrap_or("always_new").into());
        self.ui_strings.insert("gst_edit_shell_type".into(), action_edit.get("shellType").and_then(Value::as_str).unwrap_or("powershell").into());
        self.ui_strings.insert("gst_edit_shell_style".into(), action_edit.get("shellWindowStyle").and_then(Value::as_str).unwrap_or("keep_open").into());
        self.ui_strings.insert("gst_edit_shell_wdmode".into(), action_edit.get("shellWorkingDirMode").and_then(Value::as_str).unwrap_or("context_window").into());
        self.ui_flags.insert("gst_edit_shell_wt".into(), action_edit.get("shellUseWindowsTerminal").and_then(Value::as_bool).unwrap_or(false));
        self.ui_flags.insert("gst_edit_shell_admin".into(), action_edit.get("shellRunAsAdmin").and_then(Value::as_bool).unwrap_or(false));
        self.ui_values.insert("gst_edit_lua_perms".into(), json!(extract_lua_permissions(action_edit.get("permissions"))));

        let str_field = |k: &str| action_edit.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let bcmd_id_opt = action_edit.get("builtinCmd").and_then(Value::as_i64);
        let bcmd_str = bcmd_id_opt.map(|n| n.to_string()).unwrap_or_else(|| "10".into());
        let orig_name = str_field("name");
        let orig_desc = str_field("description");
        let auto_seed = if self.control_pages.gesture_edit_action_type == 2 {
            let def_lbl = bcmd_id_opt.map(builtin_command_label).unwrap_or_default();
            if orig_name.trim().is_empty() || orig_name.trim() == def_lbl.trim() { orig_name.trim().to_string() } else { String::new() }
        } else {
            String::new()
        };
        self.ui_strings.insert("gst_auto_filled_name".into(), auto_seed);
        self.ui_strings.insert("gst_edit_orig_type".into(), self.control_pages.gesture_edit_action_type.to_string());
        self.ui_strings.insert("gst_edit_orig_bcmd".into(), if self.control_pages.gesture_edit_action_type == 2 { bcmd_str.clone() } else { String::new() });
        self.ui_strings.insert("gst_edit_orig_desc".into(), orig_desc.clone());

        inp.code.update(cx, |s, cx| s.set_value(code_edit, window, cx));
        inp.name.update(cx, |s, cx| s.set_value(orig_name, window, cx));
        inp.desc.update(cx, |s, cx| s.set_value(orig_desc, window, cx));
        inp.keystroke.update(cx, |s, cx| s.set_value(str_field("keyStroke"), window, cx));
        inp.builtin_cmd.update(cx, |s, cx| s.set_value(bcmd_str, window, cx));
        inp.builtin_param.update(cx, |s, cx| s.set_value(str_field("builtinParam"), window, cx));
        inp.prog_path.update(cx, |s, cx| s.set_value(str_field("programPath"), window, cx));
        inp.prog_args.update(cx, |s, cx| s.set_value(str_field("programArgs"), window, cx));
        inp.match_cmd.update(cx, |s, cx| s.set_value(str_field("matchCmdLine"), window, cx));
        inp.match_title.update(cx, |s, cx| s.set_value(str_field("matchTitle"), window, cx));
        inp.shell_dir.update(cx, |s, cx| s.set_value(str_field("shellWorkingDir"), window, cx));
        inp.shell_cmd.update(cx, |s, cx| s.set_value(str_field("shellCommand"), window, cx));
        inp.lua.update(cx, |s, cx| s.set_value(str_field("luaScript"), window, cx));
        inp.send_text.update(cx, |s, cx| s.set_value(str_field("text"), window, cx));

        if is_ipc_connected() {
            call_rpc_fire_and_forget("settings", "gesture.setRecordingMode", json!({ "recording": true }));
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_trigger_mode_classifies_rocker_shape_and_stroke_codes() {
        assert_eq!(detect_trigger_mode_from_code("RButton+LClick"), GestureTriggerMode::Rocker);
        assert_eq!(detect_trigger_mode_from_code("LButton+RClick"), GestureTriggerMode::Rocker);
        assert_eq!(detect_trigger_mode_from_code("RButton+MClick"), GestureTriggerMode::Rocker);
        assert_eq!(detect_trigger_mode_from_code("LButton+MClick"), GestureTriggerMode::Rocker);

        assert_eq!(detect_trigger_mode_from_code("SHAPE:circle"), GestureTriggerMode::Shape);
        assert_eq!(detect_trigger_mode_from_code("Middle+SHAPE:custom_star"), GestureTriggerMode::Shape);

        assert_eq!(detect_trigger_mode_from_code(""), GestureTriggerMode::Draw);
        assert_eq!(detect_trigger_mode_from_code("D-R"), GestureTriggerMode::Draw);
        assert_eq!(detect_trigger_mode_from_code("U+LClick"), GestureTriggerMode::Draw);
        assert_eq!(detect_trigger_mode_from_code("TopEdge+WheelUp"), GestureTriggerMode::Draw);
        assert_eq!(detect_trigger_mode_from_code("Middle+Click"), GestureTriggerMode::Draw);
    }

    #[test]
    fn trigger_mode_respects_explicit_tab_override_and_falls_back_to_code() {
        assert_eq!(GestureTriggerMode::from_str_or_code(Some("manual"), "RButton+LClick"), GestureTriggerMode::Manual);
        assert_eq!(GestureTriggerMode::from_str_or_code(Some("draw"), "SHAPE:circle"), GestureTriggerMode::Draw);
        assert_eq!(GestureTriggerMode::from_str_or_code(None, "RButton+LClick"), GestureTriggerMode::Rocker);
        assert_eq!(GestureTriggerMode::from_str_or_code(Some(""), "SHAPE:triangle"), GestureTriggerMode::Shape);
        assert_eq!(GestureTriggerMode::from_str_or_code(Some("unknown"), "D-R"), GestureTriggerMode::Draw);
    }

    #[test]
    fn defaults_keep_builtin_picker_meta_adv_and_suffix_collapsed() {
        assert!(!DEFAULT_BUILTIN_PICKER_OPEN);
        assert!(!DEFAULT_META_ADV_OPEN);
        assert!(!DEFAULT_SUFFIX_BAR_OPEN);
        assert!(!DEFAULT_MANUAL_EXTRAS_OPEN);
    }

    #[test]
    fn modal_bounds_enforce_single_column_min_92vw_680px_cap() {
        let (w_wide, h_wide) = resolve_gesture_editor_modal_bounds(1920.0, 1080.0, false);
        assert!((w_wide - 680.0).abs() < 0.01);
        assert!((h_wide - 720.0).abs() < 0.01);

        let (w_narrow, h_narrow) = resolve_gesture_editor_modal_bounds(600.0, 640.0, false);
        assert!((w_narrow - 552.0).abs() < 0.01);
        assert!(h_narrow <= 608.0);

        let (w_exp, h_exp) = resolve_gesture_editor_modal_bounds(1920.0, 1080.0, true);
        assert!((w_exp - 860.0).abs() < 0.01);
        assert!(h_exp > h_wide);
    }

    #[test]
    fn should_auto_fill_name_preserves_custom_name_and_updates_auto_name() {
        assert!(should_auto_fill_gesture_name("", "", None));
        assert!(should_auto_fill_gesture_name("   ", "", Some("区域截图")));
        assert!(should_auto_fill_gesture_name("区域截图", "区域截图", Some("区域截图")));
        assert!(should_auto_fill_gesture_name("锁定屏幕", "", Some("锁定屏幕")));
        assert!(!should_auto_fill_gesture_name("我的专属截屏", "区域截图", Some("区域截图")));
        assert!(!should_auto_fill_gesture_name("Custom Action", "", Some("区域截图")));
    }

    #[test]
    fn meta_adv_summary_combines_name_note_and_advanced_flags() {
        let s1 = build_meta_adv_summary("区域截图", false, 0);
        assert!(s1.contains("区域截图"));
        assert!(!s1.contains('×'));

        let s2 = build_meta_adv_summary("区域截图", true, 2);
        assert!(s2.contains("区域截图"));
        assert!(s2.contains('2'));
        assert!(s2.contains(" · "));
    }
}
