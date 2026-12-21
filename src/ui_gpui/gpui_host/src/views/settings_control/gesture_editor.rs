// ─────────────────────────────────────────────────────────────────────────────
// settings_control/gesture_editor.rs — 鼠标手势新建/编辑悬浮模态窗与规则导入导出
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 2.0 鼠标手势新建 / 编辑居中悬浮模态窗（独立于列表滚轴，随点随现、底栏常驻）
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_gesture_editor_modal(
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
            &i18n::tr_zh_str("手势编码（如 D-R / Middle+L / LeftEdge+WheelUp）"),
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
            &i18n::tr_zh_str("动作显示名称（如 关闭标签页 / 区域截图）"),
            window,
            cx,
        );
        let gst_desc_inp = self.get_or_create_input(
            "gst-edit-desc",
            &i18n::tr_zh_str("动作说明备注（可选）"),
            window,
            cx,
        );
        let gst_ks_inp = self.get_or_create_input(
            "gst-edit-keystroke",
            &i18n::tr_zh_str("组合键（如 Alt+Left / Ctrl+W / Win+Tab）"),
            window,
            cx,
        );
        let gst_bcmd_inp = self.get_or_create_input(
            "gst-edit-builtin-cmd",
            &i18n::tr_zh_str("请选择下方内置功能"),
            window,
            cx,
        );
        let gst_bparam_inp = self.get_or_create_input(
            "gst-edit-builtin-param",
            &i18n::tr_zh_str("可选参数（分屏布局名称或工作区 ID）"),
            window,
            cx,
        );
        let gst_ppath_inp = self.get_or_create_input(
            "gst-edit-prog-path",
            &i18n::tr_zh_str("程序路径或命令（如 notepad.exe / C:\\...）"),
            window,
            cx,
        );
        let gst_pargs_inp = self.get_or_create_input(
            "gst-edit-prog-args",
            &i18n::tr_zh_str("启动参数（可选）"),
            window,
            cx,
        );
        let gst_match_cmd_inp = self.get_or_create_input(
            "gst-edit-match-cmdline",
            &i18n::tr_zh_str("可选命令行 / Profile 匹配关键字（激活/切换模式按命令行精确区分多实例）"),
            window,
            cx,
        );
        let gst_match_title_inp = self.get_or_create_input(
            "gst-edit-match-title",
            &i18n::tr_zh_str("可选窗口标题匹配关键字（激活/切换模式优先匹配含该标题的窗口）"),
            window,
            cx,
        );
        let gst_sdir_inp = self.get_or_create_input(
            "gst-edit-shell-workdir",
            &i18n::tr_zh_str("自定义工作目录（如 D:\\Projects，支持 {{dir}}）"),
            window,
            cx,
        );
        let gst_scmd_area = self.get_or_create_textarea(
            "gst-edit-shell-cmd-area",
            &i18n::tr_zh_str("多行 Shell 命令（支持 {{dir}} / {{file}} / {{title}} / {{exe}} / {{clipboard}}；keep_open 模式下可留空直接打开终端）"),
            3,
            8,
            window,
            cx,
        );
        let gst_lua_area = self.get_or_create_textarea(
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
        );
        let gst_send_text_area = self.get_or_create_textarea(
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
        );
        let cur_lua_perms = extract_lua_permissions(self.ui_values.get("gst_edit_lua_perms"));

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
        let (cur_track, cur_suffix) = split_gesture_suffix(&cur_bare);
        let has_dir_track = is_direction_track_code(cur_track);
        let is_rocker_code = is_rocker_gesture_code(&cur_code_preview);
        let rocker_globally_enabled = self
            .domains
            .get("gesture")
            .and_then(|v| v.get("enableRockerGestures"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let (exact_conflict, prefix_conflicts) = detect_gesture_conflicts(
            &cur_code_preview,
            &mappings,
            self.gesture_editing_idx,
            self.gesture_edit_instant,
        );
        let adv_opts_open = *self.ui_flags.get("gst_ed_adv_open").unwrap_or(&false);
        let active_adv_count = usize::from(self.gesture_edit_instant) + usize::from(self.gesture_edit_silent);
        let track_segs = direction_track_arrows(cur_track);

        let vp = window.viewport_size();
        let gst_expanded = *self.ui_flags.get("gst_editor_expanded").unwrap_or(&false);
        let (modal_w, modal_max_h) = crate::views::settings_view::settings_modals::resolve_modal_bounds(
            crate::views::settings_view::settings_modals::ModalSizeTier::GestureEditor,
            f32::from(vp.width),
            f32::from(vp.height),
            gst_expanded,
        );
        let is_wide_split = modal_w >= 960.0;
        let is_narrow = modal_w < 620.0;

        let prof_name_for_save = active_profile_name.clone();
        let mappings_for_save = mappings.clone();
        let triggers_for_save = active_trigger_states.clone();
        let code_in_1 = gst_code_inp.clone();
        let code_in_2 = gst_code_inp.clone();
        let code_in_3 = gst_code_inp.clone();
        let code_in_pop = gst_code_inp.clone();
        let code_in_preset = gst_code_inp.clone();
        let code_in_rocker = gst_code_inp.clone();
        let code_in_suffix = gst_code_inp.clone();
        let ks_in_rocker_qa = gst_ks_inp.clone();
        let bcmd_in_rocker_qa = gst_bcmd_inp.clone();
        let name_in_rocker_qa = gst_name_inp.clone();
        let desc_in_rocker_qa = gst_desc_inp.clone();
        let cur_ks_preview = gst_ks_inp.read(cx).value().trim().to_string();
        let rocker_quick_actions = rocker_quick_actions_for(&cur_code_preview);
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
        let lua_in_snippet = gst_lua_area.clone();
        let lua_in_save = gst_lua_area.clone();
        let send_text_in_save = gst_send_text_area.clone();
        let cur_atype = self.gesture_edit_action_type;
        let is_edit = self.gesture_editing_idx.is_some();

        let edge_chips: [(Option<&'static str>, String); 5] = [
            (None, i18n::tr_zh_str("无边缘")),
            (Some("top"), i18n::tr_zh_str("上边缘")),
            (Some("bottom"), i18n::tr_zh_str("下边缘")),
            (Some("left"), i18n::tr_zh_str("左边缘")),
            (Some("right"), i18n::tr_zh_str("右边缘")),
        ];
        let btn_chips: [(&'static str, String); 5] = [
            ("right", i18n::tr_zh_str("右键")),
            ("middle", i18n::tr_zh_str("中键")),
            ("x1", i18n::tr_zh_str("侧键X1")),
            ("x2", i18n::tr_zh_str("侧键X2")),
            ("left", i18n::tr_zh_str("左键")),
        ];
        let dir_chips: [(&'static str, String); 11] = [
            ("U", i18n::tr_zh_str("↑ 上")),
            ("D", i18n::tr_zh_str("↓ 下")),
            ("L", i18n::tr_zh_str("← 左")),
            ("R", i18n::tr_zh_str("→ 右")),
            ("UL", i18n::tr_zh_str("↖ 左上")),
            ("UR", i18n::tr_zh_str("↗ 右上")),
            ("DL", i18n::tr_zh_str("↙ 左下")),
            ("DR", i18n::tr_zh_str("↘ 右下")),
            ("WheelUp", i18n::tr_zh_str("滚轮上")),
            ("WheelDown", i18n::tr_zh_str("滚轮下")),
            ("Click", i18n::tr_zh_str("单击")),
        ];
        let trigger_presets: [(&'static str, String); 10] = [
            ("RButton+LClick", i18n::t_or_str("gesture.rocker.shortRightLeft", "右键+左点", "R-Hold + L-Click")),
            ("LButton+RClick", i18n::t_or_str("gesture.rocker.shortLeftRight", "左键+右点", "L-Hold + R-Click")),
            ("RButton+MClick", i18n::t_or_str("gesture.rocker.shortRightMiddle", "右键+中点", "R-Hold + M-Click")),
            ("LButton+MClick", i18n::t_or_str("gesture.rocker.shortLeftMiddle", "左键+中点", "L-Hold + M-Click")),
            ("TopEdge+WheelUp", i18n::tr_zh_str("上边缘滚轮上")),
            ("TopEdge+WheelDown", i18n::tr_zh_str("上边缘滚轮下")),
            ("LeftEdge+WheelUp", i18n::tr_zh_str("左边缘滚轮上")),
            ("LeftEdge+WheelDown", i18n::tr_zh_str("左边缘滚轮下")),
            ("TopEdge+Middle+Click", i18n::tr_zh_str("上边缘中键单击")),
            ("Middle+Click", i18n::tr_zh_str("中键单击")),
        ];
        let rocker_presets: [(&'static str, String, String); 4] = [
            ("RButton+LClick", i18n::t_or_str("gesture.rocker.rightTitle", "向右摇杆", "Right Rocker"), i18n::t_or_str("gesture.rocker.rightStep", "按住右键不松 → 轻点左键", "Hold Right button -> Tap Left click")),
            ("LButton+RClick", i18n::t_or_str("gesture.rocker.leftTitle", "向左摇杆", "Left Rocker"), i18n::t_or_str("gesture.rocker.leftStep", "按住左键不松（勿拖动）→ 轻点右键", "Hold Left button (no drag) -> Tap Right click")),
            ("RButton+MClick", i18n::t_or_str("gesture.rocker.middleTitle", "右中摇杆", "Right-Middle Rocker"), i18n::t_or_str("gesture.rocker.middleStep", "按住右键不松 → 轻点中键", "Hold Right button -> Tap Middle click")),
            ("LButton+MClick", i18n::t_or_str("gesture.rocker.leftMiddleTitle", "左中摇杆", "Left-Middle Rocker"), i18n::t_or_str("gesture.rocker.leftMiddleStep", "按住左键不松（勿拖动）→ 轻点中键", "Hold Left button (no drag) -> Tap Middle click")),
        ];
        let active_builtin_count = Self::active_builtin_command_count();
        let builtin_card_sub = i18n::tr_zh_fmt_str(
            "截图/锁屏等 {{count}} 项",
            &[("count", &active_builtin_count.to_string())],
        );
        let action_cards: [(i64, &'static str, String, String); 7] = [
            (2, "sparkles", i18n::tr_zh_str("内置功能"), builtin_card_sub),
            (0, "keyboard", i18n::tr_zh_str("模拟快捷键"), i18n::tr_zh_str("发送按键或组合键")),
            (6, "type", i18n::t_or_str("", "键入文本", "Type Text"), i18n::t_or_str("", "直接输入文本，不占剪贴板", "Type text directly without clipboard")),
            (3, "app-window", i18n::tr_zh_str("启动应用"), i18n::tr_zh_str("打开或切换软件")),
            (4, "terminal", i18n::tr_zh_str("终端命令"), "PowerShell / CMD".to_string()),
            (1, "code", i18n::tr_zh_str("Lua 脚本"), i18n::tr_zh_str("自定义本地自动化")),
            (5, "ban", i18n::tr_zh_str("禁用 / 无动作"), i18n::tr_zh_str("屏蔽当前软件中的全局同名手势")),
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
                        .max_w_full()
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
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.cancel_hotkey_recording_from_outside_mouse_down(cx);
                            }),
                        )
                        // ── 固定顶栏：身份标题 + 作用域与当前轨迹标签 + 关闭按钮（双击空白/标题区放大或还原） ──
                        .child(
                            super::settings_modals::attach_modal_header_double_click(
                                h_dir()
                                    .flex_shrink_0()
                                    .px(px(18.0))
                                    .py(px(13.0))
                                    .border_b_1()
                                    .border_color(pal.divider)
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0)),
                                "gst_editor_expanded",
                                cx,
                            )
                                .child(
                                    h_dir()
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
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(if is_edit {
                                                    i18n::tr_zh_str("编辑手势规则")
                                                } else {
                                                    i18n::tr_zh_str("新建手势规则")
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
                                    super::settings_modals::stop_modal_header_double_click(
                                        h_dir().flex_shrink_0().gap(px(4.0)).items_center(),
                                    )
                                        .child(self.render_modal_expand_button("gst-ed-expand", "gst_editor_expanded", cx))
                                        .child(icon_button("gst-ed-cancel", "x", i18n::tr_zh_str("关闭 (Esc)"), 28.0)
                                            .on_click(cx.listener(|this, _, _, cx| { this.close_gesture_editor(cx); }))),
                                ),
                        )
                        // ── 独立垂直平滑滚轴正文区（永不裁切、列表位置丝毫不受影响） ──
                        .child(
                            div()
                                .id("gst-editor-modal-body")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .p(px(18.0))
                                .flex()
                                .when(is_wide_split, |d| d.flex_row_dir().items_start())
                                .when(!is_wide_split, |d| d.flex_col())
                                .gap(px(16.0))
                                .child(
                                    v_flex()
                                        .when(is_wide_split, |c| c.flex_1().min_w_0())
                                        .when(!is_wide_split, |c| c.w_full().flex_shrink_0())
                                        .gap(px(14.0))
                                // ── 第 1 步：手势轨迹绘制与实时动态预览舞台（上方演播室 + 下方全宽三摇杆与推荐动作快填） ──
                                .child(
                                    v_flex()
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
                                        .gap(px(12.0))
                                        // 上半区：左侧 192×100 GPU 演播室动态预览 + 右侧屏幕直录主控区
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                                .gap(px(14.0))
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
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(8.0))
                                                        .child(
                                                            v_flex()
                                                                .gap(px(3.0))
                                                                .child(
                                                                    h_dir()
                                                                        .gap(px(8.0))
                                                                        .items_center()
                                                                        .child(
                                                                            div()
                                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                                .font_weight(
                                                                                    FontWeight::SEMIBOLD,
                                                                                )
                                                                                .text_color(pal.text_primary)
                                                                                .child(i18n::tr_zh_str("1. 录制手势轨迹")),
                                                                        )
                                                                        .when(is_screen_recording, |r| {
                                                                            r.child(pulsing_status_pill(
                                                                                "gst-scr-rec-pill",
                                                                                pal.accent,
                                                                                i18n::tr_zh_str("等待屏幕绘制"),
                                                                                pal,
                                                                            ))
                                                                        }),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                        .line_height(crate::typography::spx(18.0))
                                                                        .text_color(pal.text_muted)
                                                                        .child(if is_screen_recording {
                                                                            i18n::t_or_str(
                                                                                "gesture.rocker.recordingHint",
                                                                                "请在屏幕任意位置划出轨迹、边缘滚轮/单击，或直接按一遍双键摇杆（按住右键点左键 / 按住左键勿拖点右键 / 按住右键点中键；按 Esc 取消）",
                                                                                "Draw a stroke anywhere, scroll/click on screen edges, or perform a rocker gesture (hold Right -> tap Left/Middle, or hold Left without dragging -> tap Right; Esc to cancel)",
                                                                            )
                                                                        } else {
                                                                            i18n::t_or_str(
                                                                                "gesture.rocker.idleHint",
                                                                                "点击下方按钮后，可在屏幕任意位置直接划出轨迹、触发边缘手势或按一遍双键摇杆即录即得",
                                                                                "Click below to record strokes, edge triggers, or rocker gestures directly on screen",
                                                                            )
                                                                        }),
                                                                ),
                                                        )
                                                        .child(
                                                            h_dir()
                                                                .gap(px(8.0))
                                                                .flex_wrap()
                                                                .items_center()
                                                                .child(if is_screen_recording {
                                                                    std_button(
                                                                        "gst-cancel-screen-rec",
                                                                        i18n::tr_zh_str("取消屏幕录制 (Esc)"),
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
                                                                        i18n::tr_zh_str("在屏幕上直接绘制手势"),
                                                                        BTN_H_STANDARD,
                                                                    )
                                                                    .primary()
                                                                    .icon(t3k_btn_icon("mouse"))
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        if !is_ipc_connected() {
                                                                            this.toast_text = Some((
                                                                                i18n::tr_zh_str("请从主程序启动以使用屏幕原生手势录制；当前可展开下方手动微调"),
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
                                                                            i18n::tr_zh_str("已开启屏幕录制：请直接在屏幕任意位置或边缘划出手势 / 滚轮（Esc 取消）"),
                                                                            false,
                                                                        ));
                                                                        cx.notify();
                                                                    }))
                                                                })
                                                                .child(
                                                                    std_button(
                                                                        "gst-toggle-manual-tweak",
                                                                        if manual_tweak_open {
                                                                            i18n::tr_zh_str("收起手动微调")
                                                                        } else {
                                                                            i18n::tr_zh_str("手动微调按键 / 边缘 / 方向")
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
                                        // 下半区：全宽三摇杆指引卡（3 张清晰卡片 + 推荐高频动作一键快填）
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .p(px(11.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(if is_rocker_code {
                                                    pal.accent_border
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .gap(px(8.0))
                                                .child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .items_center()
                                                        .justify_between()
                                                        .flex_wrap()
                                                        .gap(px(6.0))
                                                        .child(
                                                            h_dir()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .child(
                                                                    lucide_svg("mouse-pointer-click", 13.5)
                                                                        .flex_shrink_0()
                                                                        .text_color(pal.accent_text),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(pal.text_primary)
                                                                        .child(i18n::t_or(
                                                                            "gesture.rocker.guideTitle",
                                                                            "双键摇杆手势（点选卡片或上方「屏幕直录」按一遍即可录入）",
                                                                            "Rocker Gestures (Click a card or press it during on-screen recording)",
                                                                        )),
                                                                ),
                                                        )
                                                        .when(is_rocker_code && !rocker_globally_enabled, |r| {
                                                            r.child(
                                                                std_button(
                                                                    "gst-ed-enable-rocker",
                                                                    i18n::t_or_str(
                                                                        "",
                                                                        "开启摇杆总开关",
                                                                        "Enable Rocker Gestures",
                                                                    ),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .ghost()
                                                                .icon(t3k_btn_icon("check"))
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    let dom = this
                                                                        .domains
                                                                        .entry("gesture".into())
                                                                        .or_insert_with(|| json!({}));
                                                                    write_dotted_value(
                                                                        dom,
                                                                        "enableRockerGestures",
                                                                        json!(true),
                                                                    );
                                                                    this.invoke_host_action_and_refresh(
                                                                        "gesture.updateSettings",
                                                                        json!({ "enableRockerGestures": true }),
                                                                        i18n::t_or_str(
                                                                            "",
                                                                            "已开启双键摇杆手势支持",
                                                                            "Enabled rocker gestures",
                                                                        ),
                                                                        "gesture",
                                                                        cx,
                                                                    );
                                                                })),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    v_flex()
                                                        .w_full()
                                                        .min_w_0()
                                                        .gap(px(8.0))
                                                        .children(rocker_presets.chunks(if is_narrow { 1 } else { 2 }).enumerate().map(
                                                            |(row_i, row_slice)| {
                                                                h_dir().w_full().min_w_0().gap(px(8.0)).children(row_slice.iter().enumerate().map(
                                                                    |(col_i, (rcode, rtitle, rstep))| {
                                                                        let ri = row_i * 2 + col_i;
                                                                        let active = cur_code_preview
                                                                            .trim()
                                                                            .eq_ignore_ascii_case(rcode);
                                                                        let cin = code_in_rocker.clone();
                                                                        let rc_val = (*rcode).to_string();
                                                                        v_flex()
                                                                            .id(SharedString::from(format!(
                                                                                "gst-rocker-pill-{ri}"
                                                                            )))
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .px(px(10.0))
                                                                    .py(px(8.0))
                                                                    .rounded(px(R_CONTROL))
                                                                    .gap(px(4.0))
                                                                    .cursor_pointer()
                                                                    .border_1()
                                                                    .when(active, |el| {
                                                                        el.bg(pal.accent_soft)
                                                                            .border_color(pal.accent_border)
                                                                    })
                                                                    .when(!active, |el| {
                                                                        el.bg(pal.surface_bg)
                                                                            .border_color(pal.border_hairline)
                                                                            .hover(move |s| {
                                                                                s.bg(pal.wash).border_color(
                                                                                    pal.border_subtle,
                                                                                )
                                                                            })
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        move |_, _, window, cx| {
                                                                            cin.update(cx, |s, cx| {
                                                                                s.set_value(
                                                                                    rc_val.clone(),
                                                                                    window,
                                                                                    cx,
                                                                                )
                                                                            });
                                                                            cx.notify();
                                                                        },
                                                                    ))
                                                                    .child(
                                                                        h_dir()
                                                                            .w_full()
                                                                            .min_w_0()
                                                                            .items_center()
                                                                            .justify_between()
                                                                            .flex_wrap()
                                                                            .gap(px(5.0))
                                                                            .child(
                                                                                div()
                                                                                    .whitespace_normal()
                                                                                    .text_start_dir()
                                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                                    .text_color(if active {
                                                                                        pal.accent_text
                                                                                    } else {
                                                                                        pal.text_primary
                                                                                    })
                                                                                    .child(rtitle.clone()),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .flex_shrink_0()
                                                                                    .px(px(6.0))
                                                                                    .py(px(1.5))
                                                                                    .rounded(px(R_CHIP))
                                                                                    .bg(pal.control_track)
                                                                                    .font_family(cached_mono_font_family())
                                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                                    .font_weight(FontWeight::MEDIUM)
                                                                                    .text_color(pal.text_muted)
                                                                                    .child(ltr_isolate(rcode)),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .w_full()
                                                                            .min_w_0()
                                                                            .whitespace_normal()
                                                                            .line_height(crate::typography::spx(17.0))
                                                                            .text_start_dir()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(if active {
                                                                                pal.accent_text
                                                                            } else {
                                                                                pal.text_secondary
                                                                            })
                                                                            .child(rstep.clone()),
                                                                    )
                                                                    },
                                                                ))
                                                            },
                                                        )),
                                                )
                                                // 选中摇杆时立即展开：单键位推荐高频动作一键快填微晶胶囊行
                                                .when(is_rocker_code && !rocker_quick_actions.is_empty(), |card| {
                                                    card.child(flat_divider(pal)).child(
                                                        v_flex()
                                                            .w_full()
                                                            .min_w_0()
                                                            .gap(px(6.0))
                                                            .child(
                                                                h_dir()
                                                                    .items_center()
                                                                    .gap(px(5.0))
                                                                    .child(
                                                                        lucide_svg("sparkles", 12.5)
                                                                            .text_color(pal.accent_text),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(pal.text_primary)
                                                                            .child(i18n::t_or(
                                                                                "gesture.rocker.quickActionsTitle",
                                                                                "推荐高频动作 · 点选即填",
                                                                                "Recommended Actions · One-Click Fill",
                                                                            )),
                                                                    ),
                                                            )
                                                            .child(
                                                                h_dir()
                                                                    .w_full()
                                                                    .min_w_0()
                                                                    .flex_wrap()
                                                                    .gap(px(6.0))
                                                                    .children(rocker_quick_actions.iter().map(|qa| {
                                                                        let is_sel = match qa.action {
                                                                            RockerActionTemplate::SendKeys(ks) => {
                                                                                cur_atype == 0
                                                                                    && cur_ks_preview.eq_ignore_ascii_case(ks)
                                                                            }
                                                                            RockerActionTemplate::BuiltinCommand(idx) => {
                                                                                cur_atype == 2 && cur_bcmd_id == idx as i64
                                                                            }
                                                                        };
                                                                        let label_txt = i18n::t_or_str(
                                                                            qa.label_i18n_key,
                                                                            qa.label_zh,
                                                                            qa.label_en,
                                                                        );
                                                                        let desc_txt = i18n::t_or_str(
                                                                            qa.desc_i18n_key,
                                                                            qa.desc_zh,
                                                                            qa.desc_en,
                                                                        );
                                                                        let name_fill = label_txt.clone();
                                                                        let desc_fill = desc_txt;
                                                                        let ks_in = ks_in_rocker_qa.clone();
                                                                        let bcmd_in = bcmd_in_rocker_qa.clone();
                                                                        let name_in = name_in_rocker_qa.clone();
                                                                        let desc_in = desc_in_rocker_qa.clone();
                                                                        let act_tpl = qa.action;
                                                                        let sub_badge = match qa.action {
                                                                            RockerActionTemplate::SendKeys(ks) => Some(ks),
                                                                            RockerActionTemplate::BuiltinCommand(_) => None,
                                                                        };
                                                                        h_dir()
                                                                            .id(SharedString::from(format!(
                                                                                "gst-rocker-qa-{}",
                                                                                qa.id
                                                                            )))
                                                                            .px(px(9.0))
                                                                            .py(px(4.5))
                                                                            .rounded(px(R_CHIP + 2.0))
                                                                            .gap(px(5.0))
                                                                            .items_center()
                                                                            .cursor_pointer()
                                                                            .border_1()
                                                                            .when(is_sel, |el| {
                                                                                el.bg(pal.accent_soft)
                                                                                    .border_color(pal.accent_border)
                                                                            })
                                                                            .when(!is_sel, |el| {
                                                                                el.bg(pal.surface_bg)
                                                                                    .border_color(pal.border_hairline)
                                                                                    .hover(move |s| {
                                                                                        s.bg(pal.wash).border_color(
                                                                                            pal.accent_border,
                                                                                        )
                                                                                    })
                                                                            })
                                                                            .on_click(cx.listener(
                                                                                move |this, _, window, cx| {
                                                                                    match act_tpl {
                                                                                        RockerActionTemplate::SendKeys(ks) => {
                                                                                            this.gesture_edit_action_type = 0;
                                                                                            ks_in.update(cx, |s, cx| {
                                                                                                s.set_value(
                                                                                                    ks.to_string(),
                                                                                                    window,
                                                                                                    cx,
                                                                                                )
                                                                                            });
                                                                                        }
                                                                                        RockerActionTemplate::BuiltinCommand(idx) => {
                                                                                            this.gesture_edit_action_type = 2;
                                                                                            bcmd_in.update(cx, |s, cx| {
                                                                                                s.set_value(
                                                                                                    idx.to_string(),
                                                                                                    window,
                                                                                                    cx,
                                                                                                )
                                                                                            });
                                                                                        }
                                                                                    }
                                                                                    name_in.update(cx, |s, cx| {
                                                                                        s.set_value(
                                                                                            name_fill.clone(),
                                                                                            window,
                                                                                            cx,
                                                                                        )
                                                                                    });
                                                                                    desc_in.update(cx, |s, cx| {
                                                                                        s.set_value(
                                                                                            desc_fill.clone(),
                                                                                            window,
                                                                                            cx,
                                                                                        )
                                                                                    });
                                                                                    cx.notify();
                                                                                },
                                                                            ))
                                                                            .when(sub_badge.is_none(), |r| {
                                                                                r.child(
                                                                                    lucide_svg("sparkles", 11.5)
                                                                                        .text_color(if is_sel {
                                                                                            pal.accent_text
                                                                                        } else {
                                                                                            pal.text_muted
                                                                                        }),
                                                                                )
                                                                            })
                                                                            .child(
                                                                                div()
                                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                                    .text_color(if is_sel {
                                                                                        pal.accent_text
                                                                                    } else {
                                                                                        pal.text_primary
                                                                                    })
                                                                                    .child(label_txt),
                                                                            )
                                                                            .when_some(sub_badge, |r, ks_str| {
                                                                                r.child(
                                                                                    div()
                                                                                        .px(px(5.0))
                                                                                        .py(px(1.0))
                                                                                        .rounded(px(4.0))
                                                                                        .bg(pal.control_track)
                                                                                        .font_family(cached_mono_font_family())
                                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                                        .font_weight(FontWeight::MEDIUM)
                                                                                        .text_color(pal.text_muted)
                                                                                        .child(ltr_isolate(ks_str)),
                                                                                )
                                                                            })
                                                                    })),
                                                            ),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .text_start_dir()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .line_height(crate::typography::spx(17.0))
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::t_or(
                                                            "gesture.rocker.autoEnableNote",
                                                            "保存并启用摇杆手势规则后，系统将自动开启「双键摇杆手势」总开关，开箱即用无需额外配置。",
                                                            "Saving an enabled rocker rule automatically turns on the global Rocker Gestures switch for immediate use.",
                                                        )),
                                                ),
                                        ),
                                )
                                // ── 轨迹末端修饰键药丸条（紧跟手势区下方，默认展开一键点选，Issue #272） ──
                                .child(
                                    v_flex()
                                        .w_full().flex_shrink_0().p(px(12.0)).rounded(px(10.0)).gap(px(8.0))
                                        .bg(pal.surface_bg).border_1()
                                        .border_color(if cur_suffix.is_some() { pal.accent_border } else { pal.border_hairline })
                                        .child(
                                            h_dir().w_full().min_w_0().items_center().justify_between().flex_wrap().gap(px(6.0))
                                                .child(
                                                    h_dir().gap(px(6.0)).items_center()
                                                        .child(lucide_svg("layers", 13.5).flex_shrink_0().text_color(if cur_suffix.is_some() { pal.accent_text } else { pal.text_secondary }))
                                                        .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_primary).child(i18n::tr_zh_str("轨迹末端修饰键（划完不松手再按）"))),
                                                )
                                                .child(if !has_dir_track {
                                                    micro_tag(i18n::tr_zh_str("先划出方向轨迹后可选"), false, pal).into_any_element()
                                                } else if cur_suffix.is_some() {
                                                    micro_tag(prev_track.clone(), true, pal).into_any_element()
                                                } else {
                                                    div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_str("划完不松手再按即可区分同名轨迹（如 ↑ + 左键）")).into_any_element()
                                                }),
                                        )
                                        .child(
                                            h_dir().w_full().min_w_0().flex_wrap().gap(px(6.0)).items_center()
                                                .children(stroke_suffix_choices().into_iter().enumerate().map(|(si, (suf_opt, lbl))| {
                                                    let disabled_tip = stroke_suffix_disabled_tip(has_dir_track, cur_btn, suf_opt);
                                                    let enabled_opt = disabled_tip.is_none();
                                                    let is_selected = has_dir_track && cur_suffix == suf_opt;
                                                    let target_suf = suf_opt;
                                                    let cin = code_in_suffix.clone();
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
                                                            el.on_click(cx.listener(move |_, _, window, cx| {
                                                                let cur = cin.read(cx).value().to_string();
                                                                let next = set_gesture_code_suffix(&cur, target_suf);
                                                                cin.update(cx, |s, cx| s.set_value(next, window, cx));
                                                                cx.notify();
                                                            }))
                                                        })
                                                        .when(is_selected, |r| r.child(lucide_svg("check", 11.5).text_color(pal.accent_text)))
                                                        .child(
                                                            div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(if is_selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                                .text_color(if is_selected { pal.accent_text } else if enabled_opt { pal.text_secondary } else { pal.text_muted })
                                                                .child(lbl),
                                                        )
                                                })),
                                        ),
                                )
                                // 冲突 / 前缀冲突实时告警横幅
                                .when_some(exact_conflict, |box_c, conflict_name| {
                                    box_c.child(
                                        div().flex_shrink_0().child(notice_banner(
                                            "circle-alert",
                                            pal.danger,
                                            i18n::tr_zh_fmt_str("手势轨迹冲突：与现有规则「{{conflict_name}}」完全重合", &[("conflict_name", &format!("{}", conflict_name))]),
                                            i18n::tr_zh_str("继续保存将覆盖该条同名轨迹的映射；如不希望覆盖，请重新在屏幕绘制或微调触发按键/边缘。"),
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
                                            i18n::tr_zh_str("即时触发可能导致手势抢占"),
                                            i18n::tr_zh_fmt_str("与以下规则互为前缀且存在「即时触发」：{{joined}}。划出更长手势时可能会被短轨迹提前截断触发。", &[("joined", &format!("{}", joined))]),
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
                                                h_dir()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("触发前缀：")),
                                                    )
                                                    .children(btn_chips.iter().map(|(bid, blbl)| {
                                                        let cin = code_in_1.clone();
                                                        let b = *bid;
                                                        selectable_chip(
                                                            SharedString::from(format!("gst-pfx-b-{bid}")),
                                                            blbl.clone(),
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
                                                            elbl.clone(),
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
                                                h_dir()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .items_center()
                                                    .children(dir_chips.iter().map(|(tok, lbl)| {
                                                        let cin = code_in_2.clone();
                                                        let t = *tok;
                                                        std_button(
                                                            SharedString::from(format!("gst-dir-{tok}")),
                                                            lbl.clone(),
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
                                                        std_button("gst-dir-pop", i18n::tr_zh_str("退格"), BTN_H_COMPACT)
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
                                                        std_button("gst-dir-clear", i18n::tr_zh_str("清空"), BTN_H_COMPACT)
                                                            .ghost()
                                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                                code_in_3.update(cx, |s, cx| s.set_value("", window, cx));
                                                                cx.notify();
                                                            })),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .gap(px(5.0))
                                                    .flex_wrap()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("常用边缘预设：")),
                                                    )
                                                    .children(trigger_presets.iter().enumerate().map(|(pi, (pcode, plbl))| {
                                                        let cin = code_in_preset.clone();
                                                        let pc = (*pcode).to_string();
                                                        std_button(
                                                            SharedString::from(format!("gst-tpre-{pi}")),
                                                            plbl.clone(),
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
                                                h_dir()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("原始编码：")),
                                                    )
                                                    .child(div().flex_1().child(Input::new(&gst_code_inp).cleanable(true)))
                                                    .when(!track_segs.is_empty(), |r| {
                                                        r.child(micro_tag(i18n::tr_zh_fmt_str("{{count}}/8 段", &[("count", &format!("{}", track_segs.len()))]), false, pal))
                                                    }),
                                            ),
                                    )
                                })
                                )
                                .child(
                                    v_flex()
                                        .when(is_wide_split, |c| c.flex_1().min_w_0())
                                        .when(!is_wide_split, |c| c.w_full().flex_shrink_0())
                                        .gap(px(10.0))
                                // ── 第 2 步：选择要执行的动作（6 张可视化动作类型卡 + 对应参数面板） ──
                                .child(
                                    v_flex()
                                        .flex_shrink_0()
                                        .gap(px(10.0))
                                        .child(
                                            h_dir()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::tr_zh_str("2. 选择要执行的动作")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_str("先选动作类型，下方配置具体内容")),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .gap(px(8.0))
                                                .children(
                                                    action_cards
                                                        .chunks(if is_narrow { 2 } else { 4 })
                                                        .map(|row| {
                                                            let pad = (if is_narrow { 2usize } else { 4usize })
                                                                .saturating_sub(row.len());
                                                        h_dir()
                                                            .w_full()
                                                            .gap(px(8.0))
                                                            .children(row.iter().map(|(tid, icon_name, title, sub)| {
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
                                                                        h_dir()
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
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(if active {
                                                                                pal.accent_text
                                                                            } else {
                                                                                pal.text_primary
                                                                            })
                                                                            .truncate()
                                                                            .child(title.clone()),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(pal.text_muted)
                                                                            .truncate()
                                                                            .child(sub.clone()),
                                                                    )
                                                            }))
                                                            .children((0..pad).map(|_| div().flex_1().min_w_0()))
                                                        }),
                                                )
                                        )
                                        // 7 类动作完整参数区
                                        .child(match cur_atype {
                                            0 => {
                                                let quick_ks: &[&'static str] = &[
                                                    "Alt+Left", "Alt+Right", "Ctrl+W", "Ctrl+Shift+T",
                                                    "Ctrl+T", "Ctrl+C", "Ctrl+V", "Win+D", "Win+Tab", "Alt+F4",
                                                ];
                                                v_flex()
                                                    .gap(px(8.0))
                                                    .child(
                                                        h_dir()
                                                            .gap(px(8.0))
                                                            .items_center()
                                                            .child(div().flex_1().child(Input::new(&gst_ks_inp).cleanable(true)))
                                                            .child(
                                                                div()
                                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                                        cx.stop_propagation();
                                                                    })
                                                                    .child(
                                                                        std_button(
                                                                            "gst-rec-hk",
                                                                            if hk_recording_gst { i18n::tr_zh_str("请按键... (Esc取消)") } else { i18n::tr_zh_str("录制按键") },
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
                                                            ),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .gap(px(5.0))
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child(i18n::tr_zh_str("常用快捷预设（点击一键填入）：")),
                                                            )
                                                            .child(
                                                                h_dir()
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
                                                .when(cur_bcmd_id == 39 || cur_bcmd_id == 40 || cur_bcmd_id == 55, |c| {
                                                    c.child(div().w_full().child(Input::new(&gst_bparam_inp).cleanable(true)))
                                                })
                                                .into_any_element(),
                                            3 => {
                                                let run_modes: [(&'static str, String); 3] = [
                                                    ("activate_or_run", i18n::tr_zh_str("激活已有窗口或启动")),
                                                    ("toggle_or_run", i18n::tr_zh_str("显隐切换（已前台则最小化）")),
                                                    ("always_new", i18n::tr_zh_str("每次新建实例")),
                                                ];
                                                v_flex()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .when(is_narrow, |d| d.flex_col())
                                                            .when(!is_narrow, |d| d.flex_row_dir())
                                                            .gap(px(8.0))
                                                            .child(div().flex_1().child(Input::new(&gst_ppath_inp).cleanable(true)))
                                                            .child(div().flex_1().child(Input::new(&gst_pargs_inp).cleanable(true))),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .gap(px(8.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child(i18n::tr_zh_str("窗口激活策略：")),
                                                            )
                                                            .child(
                                                                segmented_track(pal).flex_wrap().children(run_modes.iter().map(|(mid, mlbl)| {
                                                                    let next_m = (*mid).to_string();
                                                                    segmented_item(
                                                                        SharedString::from(format!("gst-rmode-{mid}")),
                                                                        mlbl.clone(),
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
                                                            .when(!is_narrow, |d| d.flex_row_dir())
                                                            .gap(px(8.0))
                                                            .child(div().flex_1().child(Input::new(&gst_match_cmd_inp).cleanable(true)))
                                                            .child(div().flex_1().child(Input::new(&gst_match_title_inp).cleanable(true))),
                                                    )
                                                    .into_any_element()
                                            }
                                            4 => {
                                                let win_styles: [(&'static str, String); 3] = [
                                                    ("keep_open", i18n::tr_zh_str("执行后保持窗口 (可留空命令)")),
                                                    ("normal", i18n::tr_zh_str("正常窗口执行完关闭")),
                                                    ("hidden", i18n::tr_zh_str("后台静默隐藏")),
                                                ];
                                                let wd_modes: [(&'static str, String); 3] = [
                                                    ("context_window", i18n::tr_zh_str("当前窗口目录")),
                                                    ("custom", i18n::tr_zh_str("自定义工作目录")),
                                                    ("user_home", i18n::tr_zh_str("用户主目录")),
                                                ];
                                                let vars: [(&'static str, String); 5] = [
                                                    ("{{dir}}", i18n::tr_zh_str("当前目录")),
                                                    ("{{file}}", i18n::tr_zh_str("选中文件")),
                                                    ("{{title}}", i18n::tr_zh_str("窗口标题")),
                                                    ("{{exe}}", i18n::tr_zh_str("进程路径")),
                                                    ("{{clipboard}}", i18n::tr_zh_str("剪贴板")),
                                                ];
                                                v_flex()
                                                    .gap(px(8.0))
                                                    .child(
                                                        h_dir()
                                                            .gap(px(6.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child(i18n::tr_zh_str("一键模板：")),
                                                            )
                                                            .children([
                                                                ("open_wt", i18n::tr_zh_str("在此打开终端"), "powershell", "keep_open", "context_window", true, ""),
                                                                ("open_cmd", i18n::tr_zh_str("在此打开 CMD"), "cmd", "keep_open", "context_window", false, ""),
                                                                ("copy_dir", i18n::tr_zh_str("复制当前目录路径"), "powershell", "hidden", "context_window", false, "Set-Clipboard -Value '{{dir}}'"),
                                                            ].into_iter().map(|(tid, tlbl, t_sh, t_st, t_wd, t_wt, t_cmd)| {
                                                                let sc = scmd_in_tpl.clone();
                                                                let ni = name_in_tpl.clone();
                                                                let tlbl_clk = tlbl.clone();
                                                                std_button(
                                                                    SharedString::from(format!("gst-sh-tpl-{tid}")),
                                                                    &tlbl,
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
                                                                        let lbl_set = tlbl_clk.clone();
                                                                        ni.update(cx, |s, cx| s.set_value(lbl_set, window, cx));
                                                                    }
                                                                    this.toast_text = Some((
                                                                        i18n::tr_zh_fmt_str("已套用 Shell 模板：{{name}}", &[("name", &tlbl_clk)]),
                                                                        false,
                                                                    ));
                                                                    cx.notify();
                                                                }))
                                                            })),
                                                    )
                                                    .child(
                                                        h_dir()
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
                                                                        st_lbl.clone(),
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
                                                        h_dir()
                                                            .gap(px(8.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(
                                                                segmented_track(pal).flex_wrap().children(wd_modes.iter().map(|(wm_id, wm_lbl)| {
                                                                    let next_wm = (*wm_id).to_string();
                                                                    segmented_item(
                                                                        SharedString::from(format!("gst-sh-wdm-{wm_id}")),
                                                                        wm_lbl.clone(),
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
                                                        h_dir()
                                                            .gap(px(14.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(
                                                                h_dir()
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
                                                                    .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child(i18n::tr_zh_str("优先在 Windows Terminal 中打开"))),
                                                            )
                                                            .child(
                                                                h_dir()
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
                                                                    .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child(i18n::tr_zh_str("以管理员权限运行 (UAC)"))),
                                                            ),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .gap(px(5.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("插入上下文变量：")))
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
                                            5 => h_dir()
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
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(i18n::tr_zh_str("禁用 / 无动作（无需填写额外参数）")),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .line_height(crate::typography::spx(crate::typography::LH_CAPTION))
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("在当前应用配置下触发此手势时静默忽略，彻底屏蔽全局默认同名手势且不误弹右键菜单")),
                                                        ),
                                                )
                                                .into_any_element(),
                                            6 => v_flex()
                                                .w_full()
                                                .gap(px(7.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::t_or_str(
                                                            "",
                                                            "直接通过系统按键事件输出以下文本（支持中英文与多行，绝不占用或污染剪贴板）",
                                                            "Types the text directly via Unicode input events (supports multiline text without touching clipboard)",
                                                        )),
                                                )
                                                .child(Textarea::new(&gst_send_text_area))
                                                .into_any_element(),
                                            _ => {
                                                let perm_cnt_s = cur_lua_perms.len().to_string();
                                                let perm_total_s = LUA_PERMISSION_SPECS.len().to_string();
                                                let perm_badge = tools3000_settings_model::i18n::format_interpolated(
                                                    &i18n::t_or_str(
                                                        "gesture.lua.permsBadge",
                                                        "已授权 {{count}} / {{total}} 项 t3k.* 权限",
                                                        "{{count}} / {{total}} t3k.* permissions enabled",
                                                    ),
                                                    &[("count", perm_cnt_s.as_str()), ("total", perm_total_s.as_str())],
                                                    is_rtl(),
                                                );
                                                const T3K_QUICK_SNIPPETS: &[(&str, &str)] = &[
                                                    ("toast", "t3k.toast(\"Hello!\")"),
                                                    ("proc", "local p = t3k.window.getProcess()"),
                                                    ("clip", "local s = t3k.clipboard.getText()"),
                                                    ("keys", "t3k.keyboard.sendKeys(\"Ctrl+C\")"),
                                                    ("open", "t3k.shell.open(\"https://\")"),
                                                ];
                                                v_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(8.0))
                                                    .child(
                                                        h_dir()
                                                            .w_full()
                                                            .min_w_0()
                                                            .items_center()
                                                            .justify_between()
                                                            .flex_wrap()
                                                            .gap(px(6.0))
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child(i18n::t_or_str(
                                                                        "gesture.lua.editorHint",
                                                                        "Lua 本地自动化脚本（主命名空间 t3k.*，如 t3k.toast(...)；兼容旧版 easy.* / tools3000.*）",
                                                                        "Lua local automation script (primary namespace t3k.*, e.g. t3k.toast(...); compatible with legacy easy.* / tools3000.*)",
                                                                    )),
                                                            )
                                                            .child(
                                                                h_dir()
                                                                    .gap(px(6.0))
                                                                    .items_center()
                                                                    .child(micro_tag(perm_badge, true, pal))
                                                                    .when(cur_lua_perms.len() < LUA_PERMISSION_SPECS.len(), |r| {
                                                                        r.child(
                                                                            std_button(
                                                                                "gst-lua-perm-all",
                                                                                i18n::t_or_str("", "全选默认", "Select All"),
                                                                                BTN_H_COMPACT,
                                                                            )
                                                                            .ghost()
                                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                                this.ui_values.insert(
                                                                                    "gst_edit_lua_perms".into(),
                                                                                    json!(DEFAULT_LUA_PERMISSIONS),
                                                                                );
                                                                                cx.notify();
                                                                            })),
                                                                        )
                                                                    }),
                                                            ),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .gap(px(5.0))
                                                            .flex_wrap()
                                                            .children(LUA_PERMISSION_SPECS.iter().enumerate().map(|(pi, (pkey, pzh, pen))| {
                                                                let checked = cur_lua_perms.iter().any(|x| x == pkey);
                                                                let pkey_owned = (*pkey).to_string();
                                                                selectable_chip(
                                                                    SharedString::from(format!("gst-lua-perm-{pi}")),
                                                                    i18n::t_or_str("", pzh, pen),
                                                                    checked,
                                                                    pal,
                                                                )
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    let mut next = extract_lua_permissions(
                                                                        this.ui_values.get("gst_edit_lua_perms"),
                                                                    );
                                                                    if let Some(pos) = next.iter().position(|x| x == &pkey_owned) {
                                                                        if next.len() > 1 {
                                                                            next.remove(pos);
                                                                        }
                                                                    } else {
                                                                        next.push(pkey_owned.clone());
                                                                    }
                                                                    this.ui_values.insert("gst_edit_lua_perms".into(), json!(next));
                                                                    cx.notify();
                                                                }))
                                                            })),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .w_full()
                                                            .min_w_0()
                                                            .gap(px(5.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child(i18n::t_or(
                                                                        "gesture.lua.quickApiLabel",
                                                                        "常用 t3k.* 接口（点击插入）：",
                                                                        "Quick t3k.* APIs (click to insert):",
                                                                    )),
                                                            )
                                                            .children(T3K_QUICK_SNIPPETS.iter().map(|&(sid, snippet)| {
                                                                let area = lua_in_snippet.clone();
                                                                div()
                                                                    .id(SharedString::from(format!("gst-lua-snip-{sid}")))
                                                                    .px(px(7.0))
                                                                    .py(px(2.5))
                                                                    .rounded(px(R_CHIP))
                                                                    .bg(pal.surface_elevated)
                                                                    .border_1()
                                                                    .border_color(pal.border_hairline)
                                                                    .cursor_pointer()
                                                                    .font_family(cached_mono_font_family())
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_secondary)
                                                                    .hover(move |s| {
                                                                        s.bg(pal.wash)
                                                                            .border_color(pal.accent_border)
                                                                            .text_color(pal.accent_text)
                                                                    })
                                                                    .on_click(cx.listener(move |_, _, window, cx| {
                                                                        let cur = area.read(cx).value().to_string();
                                                                        let next = if cur.trim().is_empty() {
                                                                            snippet.to_string()
                                                                        } else if cur.ends_with('\n') {
                                                                            format!("{cur}{snippet}")
                                                                        } else {
                                                                            format!("{cur}\n{snippet}")
                                                                        };
                                                                        area.update(cx, |s, cx| s.set_value(next, window, cx));
                                                                        cx.notify();
                                                                    }))
                                                                    .child(ltr_isolate(snippet))
                                                            })),
                                                    )
                                                    .child(Textarea::new(&gst_lua_area))
                                                    .into_any_element()
                                            }
                                        }),
                                )
                                // ── 第 3 步：显示名称与备注（紧跟动作选择，随选定内置功能自动同步） ──
                                .child(
                                    v_flex()
                                        .flex_shrink_0()
                                        .gap(px(8.0))
                                        .child(
                                            h_dir()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::tr_zh_str("3. 显示名称与备注")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_str("将显示在手势列表与触发提示气泡中")),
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
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("动作名称")),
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
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("备注说明（可选）")),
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
                                            h_dir()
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
                                                    h_dir()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("sliders-horizontal", 14.0)
                                                                .text_color(pal.text_muted),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(i18n::tr_zh_str("高级执行选项")),
                                                        )
                                                        .when(active_adv_count > 0, |r| {
                                                            r.child(micro_tag(
                                                                i18n::tr_zh_fmt_str("已开启 {{active_adv_count}} 项", &[("active_adv_count", &format!("{}", active_adv_count))]),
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
                                                            h_dir()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(12.0))
                                                                .child(
                                                                    v_flex()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .gap(px(2.0))
                                                                        .child(
                                                                            h_dir()
                                                                                .gap(px(6.0))
                                                                                .items_center()
                                                                                .child(
                                                                                    lucide_svg("zap", 13.5)
                                                                                        .text_color(pal.warning),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                                        .text_color(pal.text_primary)
                                                                                        .child(i18n::tr_zh_str("即时触发（不松手立即生效）")),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                                .text_color(pal.text_muted)
                                                                                .child(i18n::tr_zh_str("划完轨迹瞬间即执行，适合音量调节、连续切歌或快速切窗；开启后请避免与更长手势重叠")),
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
                                                            h_dir()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(12.0))
                                                                .child(
                                                                    v_flex()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .gap(px(2.0))
                                                                        .child(
                                                                            h_dir()
                                                                                .gap(px(6.0))
                                                                                .items_center()
                                                                                .child(
                                                                                    lucide_svg("volume-x", 13.5)
                                                                                        .text_color(pal.text_muted),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                                        .text_color(pal.text_primary)
                                                                                        .child(i18n::tr_zh_str("静默执行不弹提示")),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                                .text_color(pal.text_muted)
                                                                                .child(i18n::tr_zh_str("触发该手势时不显示屏幕中央的动作名称气泡，保持专注零打扰")),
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
                        )
                        // ── 固定底栏：清爽保存说明 + 取消 & 保存按钮（圆角贴合外层 R_OVERLAY 内壁） ──
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .px(px(18.0))
                                .py(px(12.0))
                                .bg(pal.surface_bg)
                                .rounded_b(px(R_OVERLAY - 1.0))
                                .border_t_1()
                                .border_color(pal.divider)
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("保存后将自动启用该手势所需的鼠标按键或屏幕边缘触发方式")),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(
                                            std_button("gst-ed-footer-cancel", i18n::tr_zh_str("取消"), BTN_H_STANDARD)
                                                .outline()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.close_gesture_editor(cx);
                                                })),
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
                                                let code = code_in_save.read(cx).value().trim().to_string();
                                                if code.is_empty() {
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_str("请先在屏幕绘制或输入手势轨迹编码（如 D-R / Middle+L）"),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let raw_name = name_in_save.read(cx).value().trim().to_string();
                                                let raw_desc = desc_in_save.read(cx).value().trim().to_string();
                                                let atype = this.gesture_edit_action_type;
                                                let cur_bcmd_str = bcmd_in_save.read(cx).value().trim().to_string();
                                                let desc = if is_edit {
                                                    let orig_type = this
                                                        .ui_strings
                                                        .get("gst_edit_orig_type")
                                                        .and_then(|s| s.parse::<i64>().ok());
                                                    let orig_bcmd = this
                                                        .ui_strings
                                                        .get("gst_edit_orig_bcmd")
                                                        .map(String::as_str)
                                                        .unwrap_or("");
                                                    let orig_desc = this
                                                        .ui_strings
                                                        .get("gst_edit_orig_desc")
                                                        .map(String::as_str)
                                                        .unwrap_or("");
                                                    let action_changed = orig_type.is_some_and(|ot| ot != atype)
                                                        || (atype == 2 && !orig_bcmd.is_empty() && orig_bcmd != cur_bcmd_str);
                                                    if action_changed && raw_desc == orig_desc {
                                                        String::new()
                                                    } else {
                                                        raw_desc
                                                    }
                                                } else {
                                                    raw_desc
                                                };
                                                let action_obj = match atype {
                                                    0 => {
                                                        let ks = ks_in_save.read(cx).value().trim().to_string();
                                                        if ks.is_empty() {
                                                            this.toast_text = Some((
                                                                i18n::tr_zh_str("请填写或录制要模拟发送的快捷键组合"),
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
                                                            this.toast_text = Some((i18n::tr_zh_str("请填写要执行的 Lua 脚本代码"), true));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        let nm = if raw_name.is_empty() {
                                                            i18n::tr_zh_str("Lua 自动化脚本")
                                                        } else {
                                                            raw_name
                                                        };
                                                        let perms = json!(extract_lua_permissions(
                                                            this.ui_values.get("gst_edit_lua_perms")
                                                        ));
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
                                                                i18n::tr_zh_fmt_str("请选择或输入有效的内置命令编号（0-{{MAX_BUILTIN_COMMAND_ID}}）", &[("MAX_BUILTIN_COMMAND_ID", &format!("{}", MAX_BUILTIN_COMMAND_ID))]),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        };
                                                        if !(0..=MAX_BUILTIN_COMMAND_ID).contains(&b_idx) {
                                                            this.toast_text = Some((
                                                                i18n::tr_zh_fmt_str("内置命令编号超出合法范围（0-{{MAX_BUILTIN_COMMAND_ID}}）", &[("MAX_BUILTIN_COMMAND_ID", &format!("{}", MAX_BUILTIN_COMMAND_ID))]),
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
                                                            this.toast_text = Some((i18n::tr_zh_str("请填写要运行的程序路径或命令名"), true));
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
                                                            i18n::tr_zh_str("禁用此手势")
                                                        } else {
                                                            raw_name
                                                        };
                                                        json!({
                                                            "type": 5,
                                                            "name": nm,
                                                            "description": desc,
                                                        })
                                                    }
                                                    6 => {
                                                        let txt = send_text_in_save.read(cx).value().to_string();
                                                        if txt.is_empty() {
                                                            this.toast_text = Some((
                                                                i18n::t_or_str(
                                                                    "",
                                                                    "请输入要直接键入的文本内容",
                                                                    "Please enter the text to type",
                                                                ),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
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
                                                            if first.is_empty() {
                                                                i18n::t_or_str("", "键入文本", "Type Text")
                                                            } else {
                                                                first
                                                            }
                                                        } else {
                                                            raw_name
                                                        };
                                                        json!({
                                                            "type": 6,
                                                            "name": nm,
                                                            "description": desc,
                                                            "text": txt,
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
                                                                i18n::tr_zh_str("非保持窗口模式下请填写要执行的 Shell 命令（或切换为 keep_open 直接打开终端）"),
                                                                true,
                                                            ));
                                                            cx.notify();
                                                            return;
                                                        }
                                                        let nm = if raw_name.is_empty() {
                                                            if scmd.is_empty() {
                                                                i18n::tr_zh_fmt_str("打开 {{stype}} 终端", &[("stype", &format!("{}", stype))])
                                                            } else {
                                                                i18n::tr_zh_str("Shell 命令")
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
                                                let saved_enabled_rocker =
                                                    keep_enabled && is_rocker_gesture_code(&code);
                                                if saved_enabled_rocker {
                                                    let was_rocker_on = this
                                                        .domains
                                                        .get("gesture")
                                                        .and_then(|v| v.get("enableRockerGestures"))
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    // 与后端自动激活完全同步：前端立即乐观回显并在原关闭态下主动确保开启
                                                    let dom = this
                                                        .domains
                                                        .entry("gesture".into())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "enableRockerGestures",
                                                        json!(true),
                                                    );
                                                    if !was_rocker_on && is_ipc_connected() {
                                                        call_rpc_fire_and_forget(
                                                            "settings",
                                                            "gesture.updateSettings",
                                                            json!({ "enableRockerGestures": true }),
                                                        );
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
                        ),
                )
                .into_any_element(),
        )
    }

    /// 确保手势编辑器全部 13 个输入控件已初始化（防止首次打开设置即点击编辑时漏回填）
    pub(super) fn ensure_gesture_editor_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let single_line: [(&str, String); 11] = [
            ("gst-edit-code", i18n::tr_zh_str("手势编码（如 D-R / Middle+L / LeftEdge+WheelUp）")),
            ("gst-edit-name", i18n::tr_zh_str("动作显示名称（如 关闭标签页 / 区域截图）")),
            ("gst-edit-desc", i18n::tr_zh_str("动作说明备注（可选）")),
            ("gst-edit-keystroke", i18n::tr_zh_str("组合键（如 Alt+Left / Ctrl+W / Win+Tab）")),
            ("gst-edit-builtin-cmd", i18n::tr_zh_str("请选择下方内置功能")),
            ("gst-edit-builtin-param", i18n::t_or_str("", "可选参数（分屏布局 / 工作区 / 动作流 ID）", "Optional param (layout / workspace / workflow ID)")),
            ("gst-edit-prog-path", i18n::tr_zh_str("程序路径或命令（如 notepad.exe / C:\\...）")),
            ("gst-edit-prog-args", i18n::tr_zh_str("启动参数（可选）")),
            ("gst-edit-match-cmdline", i18n::tr_zh_str("可选命令行 / Profile 匹配关键字（激活/切换模式按命令行精确区分多实例）")),
            ("gst-edit-match-title", i18n::tr_zh_str("可选窗口标题匹配关键字（激活/切换模式优先匹配含该标题的窗口）")),
            ("gst-edit-shell-workdir", i18n::tr_zh_str("自定义工作目录（如 D:\\Projects，支持 {{dir}}）")),
        ];
        for (k, ph) in single_line {
            let _ = self.get_or_create_input(k, &ph, window, cx);
        }
        let _ = self.get_or_create_textarea(
            "gst-edit-shell-cmd-area",
            &i18n::tr_zh_str("多行 Shell 命令（支持 {{dir}} / {{file}} / {{title}} / {{exe}} / {{clipboard}}；keep_open 模式下可留空直接打开终端）"),
            3,
            8,
            window,
            cx,
        );
        let _ = self.get_or_create_textarea(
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
        );
        let _ = self.get_or_create_textarea(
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
        );
    }

    /// 打开「新建手势」居中弹窗并清空全部编辑器草稿字段
    pub(super) fn open_new_gesture_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_new_gesture_editor_with_code(None, "", window, cx);
    }

    /// 打开「新建手势」居中弹窗，支持从试画沙盒直接指定目标配置集与预填轨迹编码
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
                self.gesture_active_profile_name = trimmed.to_string();
            }
        }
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
            "gst-edit-send-text",
            "gst-bcmd-search",
        ];
        for key in inputs_clear {
            if let Some(inp) = self.text_inputs.get(key).cloned() {
                inp.update(cx, |s, cx| s.set_value("", window, cx));
            }
        }
        if !preset_code.trim().is_empty() {
            if let Some(code_inp) = self.text_inputs.get("gst-edit-code").cloned() {
                let code_owned = preset_code.trim().to_string();
                code_inp.update(cx, |s, cx| s.set_value(code_owned, window, cx));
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

    /// 导出指定手势配置集（.t3kgesture.json）
    pub(super) fn trigger_gesture_export_profile(&mut self, profile_id: String, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以导出手势配置包",
                    "Standalone preview mode. Open via Tools3000.exe to export gesture packs.",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        let dirty = self.async_dirty.clone();
        call_rpc(
            "settings",
            "gesture.exportProfile",
            json!({ "profileId": profile_id }),
            move |v| {
                push_control_async("gst_export_profile", v, &dirty);
            },
        );
        self.notify_async_dirty();
    }

    /// 导入手势配置包（.t3kgesture.json，合并模式并自动刷新列表）
    pub(super) fn trigger_gesture_import_profile(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以导入手势配置包",
                    "Standalone preview mode. Open via Tools3000.exe to import gesture packs.",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        let dirty = self.async_dirty.clone();
        call_rpc(
            "settings",
            "gesture.importProfile",
            json!({ "mode": "merge" }),
            move |v| {
                push_control_async("gst_import_profile", v, &dirty);
            },
        );
        self.notify_async_dirty();
    }

    /// 按需启动轻量 1 秒倒计时刷新器（仅定时暂停态活跃，恢复或离页即停，零常驻空转）
    pub(super) fn ensure_gesture_pause_countdown_ticker(&mut self, cx: &mut Context<Self>) {
        if self.gesture_pause_ticker_seq > 0 {
            return;
        }
        self.gesture_pause_ticker_seq = 1;
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let keep_going = weak
                .update(cx, |this, cx| {
                    if this.active_page != "gesture" {
                        this.gesture_pause_ticker_seq = 0;
                        return false;
                    }
                    let (_, rem_secs, _) = resolve_gesture_pause_status(
                        this.domains.get("gesture"),
                        this.gesture_state_synced_ms,
                        now_epoch_ms(),
                    );
                    cx.notify();
                    if rem_secs == 0 {
                        this.gesture_pause_ticker_seq = 0;
                        if is_ipc_connected() {
                            this.fetch_rpc_into("gesture", "gesture.getState", json!({}), cx);
                        }
                        return false;
                    }
                    true
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        })
        .detach();
    }

    /// 打开「编辑手势」居中弹窗并无损回填 5 类动作全部字段（供行尾编辑按钮与整行双击复用）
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
        let perms = json!(extract_lua_permissions(action_edit.get("permissions")));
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
        let orig_desc = str_field("description");
        self.ui_strings
            .insert("gst_edit_orig_type".into(), self.gesture_edit_action_type.to_string());
        self.ui_strings.insert(
            "gst_edit_orig_bcmd".into(),
            if self.gesture_edit_action_type == 2 {
                bcmd_str.clone()
            } else {
                String::new()
            },
        );
        self.ui_strings
            .insert("gst_edit_orig_desc".into(), orig_desc.clone());
        let pairs: [(&str, String); 14] = [
            ("gst-edit-code", code_edit),
            ("gst-edit-name", str_field("name")),
            ("gst-edit-desc", orig_desc),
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
            ("gst-edit-send-text", str_field("text")),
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

}
