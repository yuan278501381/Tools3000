// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/onboarding.rs — 5 步全景向导弹窗 (OnboardingModal)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 使用 GPUI 原生 Canvas 分层绘制柔和顶部径向氛围微光（100% 联动深浅双主题与 6 款强调色）
fn onboarding_top_ambient_glow(pal: GpuiPalette) -> AnyElement {
    let accent = pal.accent;
    let is_dark = pal.dark;
    canvas(
        |_bounds, _w, _cx| (),
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width).max(1.0);
            let h = f32::from(bounds.size.height).max(1.0);
            let cx = x0 + w * 0.5;
            let cy = y0 - h * 0.14;

            // 28 层同心椭圆柔光叠加近似 Gaussian 径向渐隐，消除可见阶梯环，零位图开销
            const LAYERS: usize = 28;
            const SEGMENTS: usize = 64;
            let per_layer_alpha = if is_dark { 0.0072 } else { 0.0044 };
            for layer in 0..LAYERS {
                let t = layer as f32 / (LAYERS - 1) as f32;
                let frac = 1.0 - t * 0.84;
                let rx = w * 0.58 * frac;
                let ry = h * 1.08 * frac;
                let mut pb = PathBuilder::fill();
                for s in 0..=SEGMENTS {
                    let theta = (s as f32 / SEGMENTS as f32) * std::f32::consts::TAU;
                    let px_x = cx + rx * theta.cos();
                    let px_y = cy + ry * theta.sin();
                    let pt = point(px(px_x), px(px_y));
                    if s == 0 {
                        pb.move_to(pt);
                    } else {
                        pb.line_to(pt);
                    }
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, hsla(accent.h, accent.s, accent.l, per_layer_alpha));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .right_0()
    .h(px(210.0))
    .into_any_element()
}

/// 欢迎页克制低饱和彩色语义图标令牌（自动适配浅深双主题对比度）
fn onboarding_chromatic(light_hex: u32, dark_hex: u32, pal: GpuiPalette) -> (Hsla, Hsla) {
    let hex = if pal.dark { dark_hex } else { light_hex };
    (
        Hsla::from(rgb(hex)),
        hex_alpha(hex, if pal.dark { 0x26 } else { 0x16 }),
    )
}

impl SettingsAppView {
    // ═════════════════════════════════════════════════════════════════════════
    // 3. OnboardingModal — 5 步豪华全景向导（实时热键同步 + 场景展厅 + 外观层级）
    // ═════════════════════════════════════════════════════════════════════════
    fn resolve_live_onboarding_hotkey(&self, aliases: &[&str], fallback: &str) -> String {
        for item in &self.hotkeys_list {
            if let Some(n) = item.get("name").and_then(Value::as_str)
                && aliases.iter().any(|a| n.eq_ignore_ascii_case(a)) {
                    let sc = item.get("shortcut").and_then(Value::as_str).unwrap_or("").trim();
                    if !sc.is_empty() {
                        return sc.to_string();
                    }
                }
        }
        fallback.to_string()
    }

    fn complete_onboarding_and_close(
        &mut self,
        apply_appearance_choices: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if apply_appearance_choices {
            self.view_mode = self.onboarding_view_mode;
            self.advanced_expanded = matches!(self.view_mode, SettingsViewMode::Advanced);
            self.theme_mode = self.onboarding_theme.clone();
            self.surface_material = self.onboarding_material;
            set_current_surface_material(self.onboarding_material);
            let dark = match self.theme_mode.as_str() {
                "dark" => true,
                "light" => false,
                _ => detect_system_dark_mode(),
            };
            self.set_appearance(dark, self.onboarding_accent.clone(), window, cx);
            if is_ipc_connected() {
                call_rpc_fire_and_forget(
                    "settings",
                    "config.set",
                    json!({ "key": "/settings/viewMode", "value": this_view_mode_str(self.view_mode) }),
                );
                call_rpc_fire_and_forget(
                    "settings",
                    "general.updateSettings",
                    json!({
                        "theme": self.theme_mode,
                        "accentColor": self.accent,
                        "surfaceMaterial": self.surface_material.as_str(),
                        "showOnboarding": false,
                    }),
                );
            }
        } else if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "general.updateSettings",
                json!({ "showOnboarding": false }),
            );
        }
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "config.set",
                json!({ "key": "/app/onboardingCompleted", "value": true }),
            );
        }
        self.active_modal = None;
        self.toast_text = Some((
            i18n::t_or_str(
                "",
                "新手引导已完成，随时可在左侧底部重开",
                "Onboarding complete. You can reopen it anytime from the bottom of the sidebar.",
            ),
            false,
        ));
        cx.notify();
    }

    pub(super) fn render_onboarding_modal(
        &mut self,
        step: u8,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const TOTAL_STEPS: u8 = 5;
        let step_idx = (step as usize).min((TOTAL_STEPS - 1) as usize);
        let mono_font = resolved_mono_font_family(cx);
        let rtl = is_rtl();
        let vp_w_f32: f32 = window.viewport_size().width.into();
        let ob_metrics = crate::responsive_primitives::ContainerMetrics::from_logical(
            (vp_w_f32 - 64.0).max(240.0),
            crate::typography::current_ui_scale_factor(),
        );
        let stack_step2_cards = ob_metrics.is_compact_or_narrower() || vp_w_f32 < 780.0;

        // 实时从 self.hotkeys_list 读取真实快捷键（按重要度与工作流关联性组织）
        let hk_search = self.resolve_live_onboarding_hotkey(&["Toggle Search", "Search"], "Alt+Space");
        let hk_clip = self.resolve_live_onboarding_hotkey(&["Toggle Clipboard", "Clipboard"], "Alt+V");
        let hk_cap = self.resolve_live_onboarding_hotkey(&["Screenshot", "Capture"], "F1");
        let hk_pin = self.resolve_live_onboarding_hotkey(&["Pin Paste", "Paste as Pin"], "F3");
        let hk_ocr = self.resolve_live_onboarding_hotkey(&["OCR", "Text OCR"], "Alt+Shift+O");
        let hk_tr = self.resolve_live_onboarding_hotkey(&["Translate Selection", "Quick Translate"], "Alt+X");
        let hk_rec = self.resolve_live_onboarding_hotkey(&["Record", "Screen Record"], "Alt+Shift+R");
        let hk_dlg = self.resolve_live_onboarding_hotkey(&["Dialog Quick Jump"], "Ctrl+G");
        let hk_q_next = self.resolve_live_onboarding_hotkey(&["Paste Queue Next"], "Alt+Q");
        let hk_q_rec = self.resolve_live_onboarding_hotkey(&["Toggle Paste Queue Recording"], "Alt+Shift+Q");
        let hk_snap = self.resolve_live_onboarding_hotkey(&["WindowKit: Open Layout Editor"], "Win+Shift+~");
        let hk_ws = self.resolve_live_onboarding_hotkey(&["WindowKit: Open Workspace Hub"], "Win+Ctrl+~");
        let hk_super = self.resolve_live_onboarding_hotkey(&["Super Panel", "Show Super Panel"], "Alt+Shift+Space");
        let hk_todo = self.resolve_live_onboarding_hotkey(&["Open To Do", "Toggle To Do"], "Alt+Shift+D");
        let hk_remote_flush = self
            .domains
            .get("remote")
            .and_then(|v| v.get("emergencyShortcut"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(String::from)
            .unwrap_or_else(|| "Ctrl+Alt+Backspace".to_string());

        let showcase_tab = self
            .ui_strings
            .get("ob_showcase_tab")
            .cloned()
            .unwrap_or_else(|| "windows".to_string());

        let ob_accent_canonical = normalize_accent_id(&self.onboarding_accent);
        let ob_accent_label =
            localized_accent_label(ob_accent_canonical, find_accent_spec(ob_accent_canonical).label_zh);

        // 弹窗内悬浮卡片衬底：全部接入单一事实源，严格随 5 档材质自适应（半透呈微晶光感、暖纸呈温润宣纸）
        let card_bg = pal.surface_bg;
        let inner_well_bg = pal.surface_elevated;
        let icon_tile_bg = pal.surface_elevated;
        let icon_tile_border = pal.border_subtle;

        // 居中画廊式页头辅助（Step 0 独立大标题零副标题，其余步骤大标题 + 克制居中副标题）
        let gallery_header = |title: SharedString, subtitle: Option<SharedString>| {
            v_flex()
                .w_full()
                .items_center()
                .text_center()
                .gap(px(6.0))
                .mb(px(if subtitle.is_some() { 18.0 } else { 26.0 }))
                .child(
                    div()
                        .text_size(crate::typography::fpx(if subtitle.is_some() { 22.5 } else { 25.5 }))
                        .font_weight(FontWeight::BOLD)
                        .text_color(pal.text_primary)
                        .child(title),
                )
                .when_some(subtitle, |col, sub| {
                    col.child(
                        div()
                            .max_w(px(620.0))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .line_height(crate::typography::spx(19.5))
                            .text_color(pal.text_muted)
                            .child(sub),
                    )
                })
        };

        let step_body: AnyElement = match step_idx {
            // ── Step 0: 严格对齐旗舰参考图 4×2 能力橱窗（纯白微晶图标盒 + 精准 8 大核心模块文案）──
            0 => {
                let cards: &[(&str, &str, &str, &str, &str)] = &[
                    (
                        "search",
                        "全能秒搜",
                        "Instant Search",
                        "文件、内容、书签、应用与命令一站聚合，毫秒级极速定位",
                        "Search files, content, bookmarks, apps, and commands in milliseconds",
                    ),
                    (
                        "camera",
                        "截图、贴图与原位翻译",
                        "Capture, Pin & Translate",
                        "智能标注贴图、长截图、多语离线 OCR、原位与全局划词翻译",
                        "Smart annotation pins, scrolling capture, offline OCR, and in-place translation",
                    ),
                    (
                        "mouse",
                        "全局手势与边缘控制",
                        "Gestures & Screen Edges",
                        "自定义鼠标手势、边缘触发与 Lua 脚本扩展，内置专业软件右键避让",
                        "Custom mouse gestures, screen-edge triggers, Lua automation, and app exclusions",
                    ),
                    (
                        "list-ordered",
                        "持久化剪贴板与粘贴队列",
                        "Clipboard & Paste Queue",
                        "跨重启不丢失，支持 Alt+Q 顺序接力粘贴、多行拆弹与 Tab 自动连填表单",
                        "Persistent across restarts with Alt+Q sequential paste, multi-line split, and Tab auto-fill",
                    ),
                    (
                        "layout-grid",
                        "磁吸分屏与工作区快照",
                        "Snap Zones & Workspaces",
                        "拖窗按 Shift 磁吸分屏、一键捕获/恢复整套桌面工作区与增强 Alt+Tab",
                        "Hold Shift while dragging to snap windows, restore workspace layouts, and enhanced Alt+Tab",
                    ),
                    (
                        "folder-symlink",
                        "文件对话框快跳",
                        "Dialog Quick Jump",
                        "打开/保存框按 Ctrl+G 一键直达目录，支持内嵌即搜与路径记忆",
                        "Press Ctrl+G in Open/Save dialogs to jump straight to favorite and recent folders",
                    ),
                    (
                        "video",
                        "电影级自动运镜录屏",
                        "Cinematic Screen Recording",
                        "点击自动平滑推拉、音轨波形剪辑与一键导出高清 MP4/GIF",
                        "Auto-zoom cursor tracking, audio waveform trim, and crisp MP4/GIF export",
                    ),
                    (
                        "cast",
                        "演示放大与远控守护",
                        "Presentation & Remote Guard",
                        "双击 Ctrl 电影级交互放大、聚光灯、按键回显与远控防卡键",
                        "Double-tap Ctrl for interactive zoom, spotlight, keycast HUD, and stuck-key guard",
                    ),
                ];
                v_flex()
                    .w_full()
                    .items_center()
                    .child(gallery_header(i18n::t_or("", "欢迎使用 Tools3000", "Welcome to Tools3000"), None))
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(812.0))
                            .gap(px(11.0))
                            .children((0..2).map(|row_i| {
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(11.0))
                                    .items_stretch()
                                    .children((0..4).map(|col_i| {
                                        let idx = row_i * 4 + col_i;
                                        let (ic, title_zh, title_en, desc_zh, desc_en) = cards[idx];
                                        v_flex()
                                            .id(SharedString::from(format!("ob-feat-{idx}")))
                                            .flex_1()
                                            .min_w_0()
                                            .min_h(px(158.0))
                                            .px(px(9.0))
                                            .py(px(15.0))
                                            .rounded(px(13.0))
                                            .bg(card_bg)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .shadow(card_shadows(pal.dark))
                                            .items_center()
                                            .justify_center()
                                            .text_center()
                                            .gap(px(8.5))
                                            .hover(move |s| {
                                                s.border_color(pal.accent_border).bg(if pal.dark {
                                                    pal.wash_strong
                                                } else {
                                                    pal.surface_elevated
                                                })
                                            })
                                            // 复刻参考图纯白微晶立体小方盒（细腻描边 + 轻影 + 主题色精致矢量图标）
                                            .child(
                                                div()
                                                    .size(px(36.0))
                                                    .rounded(px(9.5))
                                                    .bg(icon_tile_bg)
                                                    .border_1()
                                                    .border_color(icon_tile_border)
                                                    .shadow(pill_shadows(pal.dark))
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(lucide_svg(ic, 18.5).text_color(pal.accent_text)),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or("", title_zh, title_en)),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .line_height(crate::typography::spx(18.0))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or("", desc_zh, desc_en)),
                                            )
                                    }))
                            })),
                    )
                    .into_any_element()
            }
            // ── Step 1: 按重要度与工作流关联性编排的 2×6 核心快捷键矩阵 + 逼真 3D 实体机械键帽 ──
            1 => {
                let rows: Vec<(&str, u32, u32, SharedString, String)> = vec![
                    ("search", 0x2563EB, 0x60A5FA, i18n::t_or("", "全局搜索", "Instant Search"), hk_search.clone()),
                    ("clipboard-list", 0x0284C7, 0x38BDF8, i18n::t_or("", "历史剪贴板", "Clipboard History"), hk_clip.clone()),
                    ("camera", 0x16A34A, 0x4ADE80, i18n::t_or("", "区域截图与标注", "Region Capture & Annotate"), hk_cap.clone()),
                    ("pin", 0xEA580C, 0xFB923C, i18n::t_or("", "剪贴板直接贴图", "Pin Clipboard to Screen"), hk_pin.clone()),
                    ("scan-text", 0xDB2777, 0xF472B6, i18n::t_or("", "离线文字识别 (OCR)", "Offline Text OCR"), hk_ocr.clone()),
                    ("globe", 0x0891B2, 0x22D3EE, i18n::t_or("", "划词 / 原位翻译", "Selection / In-Place Translate"), hk_tr.clone()),
                    ("video", 0xD97706, 0xFBBF24, i18n::t_or("", "电影级区域录屏", "Cinematic Region Recorder"), hk_rec.clone()),
                    ("folder-symlink", 0xCA8A04, 0xFCD34D, i18n::t_or("", "文件对话框快跳", "Dialog Quick Jump"), hk_dlg.clone()),
                    ("play", 0xE11D48, 0xFB7185, i18n::t_or("", "粘贴队列 · 连续录制", "Paste Queue · Record"), hk_q_rec.clone()),
                    ("list-ordered", 0x059669, 0x34D399, i18n::t_or("", "粘贴队列 · 顺序粘贴", "Paste Queue · Paste Next"), hk_q_next.clone()),
                    ("layout-grid", 0x4F46E5, 0x818CF8, i18n::t_or("", "磁吸分屏 · 布局编辑", "Snap Zones · Layout Editor"), hk_snap.clone()),
                    ("app-window", 0x7C3AED, 0xA78BFA, i18n::t_or("", "工作区快照面板", "Workspace Snapshot Hub"), hk_ws.clone()),
                ];
                v_flex()
                    .w_full()
                    .items_center()
                    .child(gallery_header(
                        i18n::t_or("", "核心快捷键一图掌握", "Essential Shortcuts at a Glance"),
                        Some(i18n::t_or(
                            "",
                            "按日常高频与工作流顺序排列，所有键位实时同步自您的真实配置，随时可在「快捷键一览」调整",
                            "Ordered by daily workflow frequency and synced live with your configuration; customize anytime in Shortcuts",
                        )),
                    ))
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(768.0))
                            .gap(px(12.0))
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap(px(8.5))
                                    .children((0..6).map(|r_i| {
                                        let render_cell = |idx: usize| {
                                            let (ic, l_hex, d_hex, ref lbl, ref combo) = rows[idx];
                                            let (fg, _) = onboarding_chromatic(l_hex, d_hex, pal);
                                            h_dir()
                                                .id(SharedString::from(format!("ob-hk-{idx}")))
                                                .flex_1()
                                                .min_w_0()
                                                .h(px(42.0))
                                                .px(px(13.0))
                                                .rounded(px(10.5))
                                                .bg(card_bg)
                                                .border_1()
                                                .border_color(pal.border_subtle)
                                                .shadow(card_shadows(pal.dark))
                                                .hover(move |s| {
                                                    s.border_color(pal.accent_border).bg(pal.accent_soft)
                                                })
                                                .items_center()
                                                .justify_between()
                                                .gap(px(10.0))
                                                .child(
                                                    h_dir()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(8.5))
                                                        .items_center()
                                                        .child(lucide_svg(ic, 15.0).flex_shrink_0().text_color(fg))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .child(lbl.clone()),
                                                        ),
                                                )
                                                .child(div().flex_shrink_0().child(physical_keycap(combo, mono_font.clone(), pal)))
                                        };
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(10.0))
                                            .child(render_cell(r_i * 2))
                                            .child(render_cell(r_i * 2 + 1))
                                    })),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .px(px(14.0))
                                    .py(px(9.5))
                                    .rounded(px(11.0))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .gap(px(6.5))
                                            .items_center()
                                            .child(lucide_svg("search", 13.5).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or("", "全能搜索前缀语法", "Search Prefix Syntax")),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(physical_syntax_keycap("app:", false, mono_font.clone(), pal))
                                            .child(physical_syntax_keycap("bm:", false, mono_font.clone(), pal))
                                            .child(physical_syntax_keycap("cmd:", false, mono_font.clone(), pal))
                                            .child(physical_syntax_keycap("content:", false, mono_font.clone(), pal))
                                            .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_muted).child("+"))
                                            .child(physical_syntax_keycap("Space", true, mono_font.clone(), pal))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or("", "QuickLook 预览", "QuickLook Preview")),
                                            ),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            // ── Step 2: 手势与高频场景双翼实战展厅（分屏工作区 / 粘贴队列 / 演示与远控 / 动作流与待办）──
            2 => {
                let gestures: &[(&str, &str, &str)] = &[
                    ("↓", "最小化窗口", "Minimize"),
                    ("↑", "最大化窗口", "Maximize"),
                    ("←", "后退页面", "Back"),
                    ("→", "前进页面", "Forward"),
                    ("↓ →", "关闭标签页", "Close Tab"),
                    ("→ ↓", "恢复关闭标签", "Reopen Tab"),
                ];
                let tab_items: Vec<(&str, u32, u32, SharedString, Option<String>)> = match showcase_tab.as_str() {
                    "queue" => vec![
                        ("play", 0xE11D48, 0xFB7185, i18n::t_or("", "开启连续录制后，多次 Ctrl+C 将自动按顺序排队装弹", "Enable recording and repeated Ctrl+C copies are queued sequentially"), Some(hk_q_rec.clone())),
                        ("list-ordered", 0x059669, 0x34D399, i18n::t_or("", "在目标表单逐条顺序粘贴，普通 Ctrl+V 完全不受影响", "Paste items one by one into target forms without affecting regular Ctrl+V"), Some(hk_q_next.clone())),
                        ("layers", 0x0284C7, 0x38BDF8, i18n::t_or("", "剪贴板支持多行文本一键拆弹入队，悬浮胶囊点击「Tab 连填」自动跳格", "Split multi-line text into queue items and click Tab Fill to auto-advance fields"), None),
                        ("sparkles", 0xD97706, 0xFBBF24, i18n::t_or("", "零抢焦点悬浮胶囊实时预览下一条，点击红标 REC 随时停录或清空", "Non-focus floating pill previews the next item; click REC to stop or clear anytime"), None),
                    ],
                    "present" => vec![
                        ("sparkles", 0x0284C7, 0x38BDF8, i18n::t_or("", "双击 Ctrl 启动交互式屏幕放大或聚光灯聚焦，放大态仍可正常打字", "Double-tap Ctrl for interactive screen zoom or spotlight while keeping full typing"), Some("Double+Ctrl".into())),
                        ("keyboard", 0x7C3AED, 0xA78BFA, i18n::t_or("", "内置原生按键回显 HUD 与三键分色水波纹，教学演示更直观", "Built-in native Keycast HUD and color-coded mouse ripples make demos crystal clear"), None),
                        ("cast", 0x4F46E5, 0x818CF8, i18n::t_or("", "远控客户端（RDP / RustDesk / ToDesk / 向日葵）获焦时自动让出热键", "Automatically yields hotkeys when remote desktop clients (RDP / RustDesk / ToDesk) are focused"), None),
                        ("rotate-ccw", 0xDC2626, 0xF87171, i18n::t_or("", "修饰键卡死时一键 11 通道应急冲刷释放全部卡键状态", "One-key 11-channel emergency flush immediately releases any stuck modifier keys"), Some(hk_remote_flush.clone())),
                    ],
                    "workflows" => vec![
                        ("zap", 0x7C3AED, 0xA78BFA, i18n::t_or("", "超级动作面板：选中文字或文件一键呼出动作流，支持无弹窗原位翻译替换", "Super Panel: trigger action flows on selected text or files, including in-place translation"), Some(hk_super.clone())),
                        ("sliders-horizontal", 0x0067C0, 0x60A5FA, i18n::t_or("", "自由编排工作流：将截图、OCR、翻译、短语与系统命令按快捷键或手势任意串联", "Custom Workflows: chain capture, OCR, translate, snippets, and commands via hotkeys or gestures"), None),
                        ("square-check", 0x059669, 0x34D399, i18n::t_or("", "独立任务栏待办：原生纯 Rust + WAL 零丢失存储，支持我的一天、循环与子步骤", "Standalone Taskbar To Do: native Rust + WAL storage with My Day, recurrence, and subtasks"), Some(hk_todo.clone())),
                        ("download", 0xD97706, 0xFBBF24, i18n::t_or("", "Microsoft To Do 一键无损迁移：自动探测本机数据库，100% 保留清单与任务原序", "One-click lossless migration from Microsoft To Do preserving all lists and task ordering"), None),
                    ],
                    // 默认首发「分屏与工作区」，紧承首页核心能力矩阵
                    _ => vec![
                        ("layout-grid", 0x4F46E5, 0x818CF8, i18n::t_or("", "拖窗时按住 Shift 或右键磁吸分区，随时定制多屏网格布局", "Hold Shift or right-click while dragging windows to snap into custom multi-monitor zones"), Some(hk_snap.clone())),
                        ("app-window", 0x7C3AED, 0xA78BFA, i18n::t_or("", "一键快照当前打开应用与窗口排布，随时整套恢复桌面工作区", "Capture open apps and window layouts into workspace snapshots and restore in one click"), Some(hk_ws.clone())),
                        ("layers", 0x0284C7, 0x38BDF8, i18n::t_or("", "Quick Switch 增强 Alt+Tab 支持拼音搜窗、置顶、透明度与托盘收纳", "Quick Switch upgrades Alt+Tab with fuzzy window search, always-on-top, opacity, and tray dock"), None),
                        ("zap", 0x059669, 0x34D399, i18n::t_or("", "独立纯 Rust 引擎仅占约 1 MB，停用即零后台开销", "Standalone pure-Rust engine takes ~1 MB RAM and zero overhead when disabled"), None),
                    ],
                };

                v_flex()
                    .w_full()
                    .items_center()
                    .child(gallery_header(
                        i18n::t_or("", "手势操控与高频场景实战", "Gestures & High-Frequency Workflows"),
                        Some(i18n::t_or(
                            "",
                            "按住鼠标右键划动手势，并在右侧探索分屏工作区、粘贴队列、演示远控与动作流待办",
                            "Hold the right mouse button to draw gestures, and explore snap zones, paste queue, presentation, and workflows",
                        )),
                    ))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(796.0))
                            .flex()
                            .when(stack_step2_cards, |d| d.flex_col())
                            .when(!stack_step2_cards, |d| d.flex_row_dir().items_stretch())
                            .gap(px(14.0))
                            // 左翼：鼠标手势 2×3 精致横向胶囊 + 浅蓝边缘滚轮提示
                            .child(
                                v_flex()
                                    .when(stack_step2_cards, |d| d.w_full().min_w(px(0.0)))
                                    .when(!stack_step2_cards, |d| {
                                        d.flex_1().min_w(px(220.0)).max_w(px(340.0))
                                    })
                                    .p(px(15.0))
                                    .rounded(px(14.0))
                                    .bg(card_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .shadow(card_shadows(pal.dark))
                                    .gap(px(10.0))
                                    .child(
                                        h_dir()
                                            .pb(px(8.0))
                                            .border_b_1()
                                            .border_color(pal.divider)
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(lucide_svg("mouse", 15.0).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or("", "右键高频鼠标手势", "Right-Click Mouse Gestures")),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .gap(px(7.5))
                                            .children((0..3).map(|ri| {
                                                let g_card = |(arrow, lbl_zh, lbl_en): (&'static str, &'static str, &'static str)| {
                                                    h_dir()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .px(px(8.0))
                                                        .py(px(7.0))
                                                        .rounded(px(9.0))
                                                        .bg(inner_well_bg)
                                                        .items_center()
                                                        .gap(px(8.0))
                                                        .child(
                                                            div()
                                                                .size(px(28.0))
                                                                .rounded(px(7.0))
                                                                .bg(pal.accent_soft)
                                                                .flex_shrink_0()
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(pal.accent_text)
                                                                .child(ltr_isolate(arrow)),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .whitespace_normal()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .child(i18n::t_or("", lbl_zh, lbl_en)),
                                                        )
                                                };
                                                h_dir()
                                                    .gap(px(7.5))
                                                    .child(g_card(gestures[ri * 2]))
                                                    .child(g_card(gestures[ri * 2 + 1]))
                                            })),
                                    )
                                    .child(
                                        h_dir()
                                            .mt(px(2.0))
                                            .p(px(10.0))
                                            .rounded(px(10.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .gap(px(8.0))
                                            .items_start()
                                            .child(lucide_svg("sliders-horizontal", 14.0).flex_shrink_0().text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .line_height(crate::typography::spx(17.5))
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "屏幕左右边缘滚动滚轮：直接调节系统音量或外接显示器硬件亮度",
                                                        "Scroll at the left/right screen edges to adjust system volume or external monitor brightness",
                                                    )),
                                            ),
                                    ),
                            )
                            // 右翼：4 联场景实战展厅（分屏工作区 / 粘贴队列 / 演示与远控 / 动作流与待办）
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(15.0))
                                    .rounded(px(14.0))
                                    .bg(card_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .shadow(card_shadows(pal.dark))
                                    .gap(px(10.0))
                                    .child(
                                        segmented_track(pal).w_full().flex_wrap().children(
                                            [
                                                ("windows", "分屏工作区", "Workspaces"),
                                                ("queue", "粘贴队列", "Paste Queue"),
                                                ("present", "演示与远控", "Present & Remote"),
                                                ("workflows", "动作流与待办", "Flows & To Do"),
                                            ]
                                            .into_iter()
                                            .map(|(tid, lbl_zh, lbl_en)| {
                                                let active = showcase_tab == tid;
                                                let nt = tid.to_string();
                                                segmented_item(
                                                    SharedString::from(format!("ob-sc-{tid}")),
                                                    i18n::t_or("", lbl_zh, lbl_en),
                                                    active,
                                                    26.0,
                                                    pal,
                                                )
                                                .flex_1()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert("ob_showcase_tab".into(), nt.clone());
                                                    cx.notify();
                                                }))
                                            }),
                                        ),
                                    )
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(7.5))
                                            .children(tab_items.into_iter().map(|(ic, l_hex, d_hex, txt, kbd_opt)| {
                                                let (fg, bg_tint) = onboarding_chromatic(l_hex, d_hex, pal);
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .px(px(10.0))
                                                    .py(px(8.5))
                                                    .rounded(px(9.5))
                                                    .bg(inner_well_bg)
                                                    .gap(px(9.0))
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        h_dir()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .gap(px(9.0))
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .size(px(26.0))
                                                                    .rounded(px(7.0))
                                                                    .bg(bg_tint)
                                                                    .flex_shrink_0()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .child(lucide_svg(ic, 13.5).text_color(fg)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .whitespace_normal()
                                                                    .text_start_dir()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .line_height(crate::typography::spx(17.5))
                                                                    .text_color(pal.text_primary)
                                                                    .child(txt),
                                                            ),
                                                    )
                                                    .when_some(kbd_opt, |row, combo| {
                                                        row.child(div().flex_shrink_0().child(physical_keycap(&combo, mono_font.clone(), pal)))
                                                    })
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            // ── Step 3: 定制您的专属工作区（居中画廊风：视图层级 + 迷你窗口主题预览 + 5 档材质 + 6 色强调色）──
            3 => v_flex()
                .w_full()
                .items_center()
                .child(
                    v_flex()
                        .w_full()
                        .items_center()
                        .text_center()
                        .gap(px(5.0))
                        .mb(px(14.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_DISPLAY))
                                .font_weight(FontWeight::BOLD)
                                .text_color(pal.text_primary)
                                .child(i18n::t_or("", "定制您的专属工作区", "Personalize Your Workspace")),
                        )
                        .child(
                            div()
                                .max_w(px(620.0))
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .text_color(pal.text_muted)
                                .child(i18n::t_or(
                                    "",
                                    "视图层级仅控制设置项展示详略，绝不擅自开关您已启用或停用的任何功能模块",
                                    "View density only adjusts how many settings are shown and never toggles your enabled modules",
                                )),
                        ),
                )
                .child(
                    v_flex()
                        .w_full()
                        .max_w(px(760.0))
                        .gap(px(9.5))
                        // 1. 视图层级 3 联居中卡
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(10.0))
                                .items_stretch()
                                .children(
                                    [
                                        (SettingsViewMode::Simple, "sparkles", "简洁模式", "Simple", "仅展示核心开关与热键，隐藏进阶参数", "Core switches and shortcuts only"),
                                        (SettingsViewMode::Standard, "sliders-horizontal", "标准模式 · 推荐", "Standard · Recommended", "兼顾日常高效配置与进阶调优选项", "Balanced daily controls and tuning options"),
                                        (SettingsViewMode::Advanced, "layers", "高级模式", "Advanced", "直接展开全部 190+ 项底层精细参数", "Expose all 190+ advanced parameters"),
                                    ]
                                    .into_iter()
                                    .map(|(vm, ic, title_zh, title_en, desc_zh, desc_en)| {
                                        let active = self.onboarding_view_mode == vm;
                                        v_flex()
                                            .id(SharedString::from(format!("ob-vm-{}", vm.as_str())))
                                            .flex_1()
                                            .min_w_0()
                                            .px(px(12.0))
                                            .py(px(10.5))
                                            .rounded(px(12.0))
                                            .cursor_pointer()
                                            .bg(card_bg)
                                            .shadow(pill_shadows(pal.dark))
                                            .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                                            .when(!active, |el| {
                                                el.border_1()
                                                    .border_color(pal.border_subtle)
                                                    .hover(move |s| s.border_color(pal.accent_border))
                                            })
                                            .items_center()
                                            .text_center()
                                            .gap(px(5.0))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.onboarding_view_mode = vm;
                                                cx.notify();
                                            }))
                                            .child(
                                                h_dir()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg(ic, 14.5).text_color(if active {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_secondary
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
                                                            .child(i18n::t_or("", title_zh, title_en)),
                                                    )
                                                    .when(active, |r| {
                                                        r.child(lucide_svg("check", 13.5).text_color(pal.accent_text))
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .line_height(crate::typography::spx(16.5))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or("", desc_zh, desc_en)),
                                            )
                                    }),
                                ),
                        )
                        // 2. 迷你窗口可视化主题预览 3 联卡
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(10.0))
                                .children(
                                    [
                                        ("system", "跟随系统", "System"),
                                        ("light", "浅色瓷白", "Light"),
                                        ("dark", "深色曜石", "Dark"),
                                    ]
                                    .into_iter()
                                    .map(|(tid, label_zh, label_en)| {
                                        let active = self.onboarding_theme == tid;
                                        let next_t = tid.to_string();
                                        let preview_half = |is_dark_half: bool| {
                                            h_flex()
                                                .flex_1()
                                                .h_full()
                                                .bg(rgb(if is_dark_half { 0x13151B } else { 0xFAFAFC }))
                                                .child(
                                                    v_flex()
                                                        .w(px(26.0))
                                                        .h_full()
                                                        .p(px(5.0))
                                                        .gap(px(3.5))
                                                        .bg(rgb(if is_dark_half { 0x0E1014 } else { 0xF2F3F6 }))
                                                        .child(div().h(px(3.5)).w(px(12.0)).rounded(px(2.0)).bg(pal.accent))
                                                        .child(div().h(px(3.0)).w(px(14.0)).rounded(px(2.0)).bg(rgb(if is_dark_half { 0x2F3340 } else { 0xD4D7DF })))
                                                        .child(div().h(px(3.0)).w(px(10.0)).rounded(px(2.0)).bg(rgb(if is_dark_half { 0x2F3340 } else { 0xD4D7DF }))),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .p(px(5.5))
                                                        .gap(px(4.5))
                                                        .child(div().h(px(3.5)).w(px(34.0)).rounded(px(2.0)).bg(rgb(if is_dark_half { 0x3B4050 } else { 0xCDD3DC })))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .w_full()
                                                                .rounded(px(4.0))
                                                                .bg(rgb(if is_dark_half { 0x1A1D25 } else { 0xFFFFFF }))
                                                                .border_1()
                                                                .border_color(rgb(if is_dark_half { 0x2B303D } else { 0xE5E7EB })),
                                                        ),
                                                )
                                        };
                                        v_flex()
                                            .id(SharedString::from(format!("ob-theme-{tid}")))
                                            .flex_1()
                                            .min_w_0()
                                            .p(px(9.0))
                                            .rounded(px(12.0))
                                            .cursor_pointer()
                                            .bg(card_bg)
                                            .shadow(pill_shadows(pal.dark))
                                            .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                                            .when(!active, |el| {
                                                el.border_1()
                                                    .border_color(pal.border_subtle)
                                                    .hover(move |s| s.border_color(pal.accent_border))
                                            })
                                            .items_center()
                                            .gap(px(6.5))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.onboarding_theme = next_t.clone();
                                                let dark = match next_t.as_str() {
                                                    "dark" => true,
                                                    "light" => false,
                                                    _ => detect_system_dark_mode(),
                                                };
                                                this.theme_mode = next_t.clone();
                                                this.set_appearance(dark, this.onboarding_accent.clone(), window, cx);
                                            }))
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .h(px(44.0))
                                                    .rounded(px(7.0))
                                                    .overflow_hidden()
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .when(tid == "system", |r| r.child(preview_half(false)).child(preview_half(true)))
                                                    .when(tid == "light", |r| r.child(preview_half(false)))
                                                    .when(tid == "dark", |r| r.child(preview_half(true))),
                                            )
                                            .child(
                                                h_dir()
                                                    .gap(px(5.0))
                                                    .items_center()
                                                    .when(active, |r| {
                                                        r.child(lucide_svg("square-check", 13.0).text_color(pal.accent_text))
                                                    })
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if active { pal.accent_text } else { pal.text_primary })
                                                            .child(i18n::t_or("", label_zh, label_en)),
                                                    ),
                                            )
                                    }),
                                ),
                        )
                        // 3. 表面材质 5 档实时切换条
                        .child(
                            h_dir()
                                .w_full()
                                .px(px(15.0))
                                .py(px(8.5))
                                .rounded(px(12.0))
                                .bg(card_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .shadow(pill_shadows(pal.dark))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .flex_shrink_0()
                                        .child(lucide_svg("layers", 14.0).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(i18n::t_or("", "窗口表面材质", "Window Material")),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(5.5))
                                        .items_center()
                                        .flex_wrap()
                                        .children(MATERIAL_PRESETS.iter().map(|spec| {
                                            let active = self.onboarding_material == spec.material;
                                            let next_m = spec.material;
                                            let tip_s = localized_material_desc(spec.material);
                                            h_dir()
                                                .id(SharedString::from(format!("ob-mat-{}", spec.id)))
                                                .h(px(26.0))
                                                .px(px(10.0))
                                                .rounded(px(7.0))
                                                .cursor_pointer()
                                                .items_center()
                                                .gap(px(4.5))
                                                .when(active, |el| {
                                                    el.bg(pal.accent_soft)
                                                        .border_1()
                                                        .border_color(pal.accent_border)
                                                })
                                                .when(!active, |el| {
                                                    el.bg(inner_well_bg)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .hover(move |s| s.border_color(pal.accent_border))
                                                })
                                                .tooltip(move |w, cx| Tooltip::new(tip_s.clone()).build(w, cx))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.onboarding_material = next_m;
                                                    this.set_surface_material(next_m, window, cx);
                                                }))
                                                .child(
                                                    div()
                                                        .whitespace_nowrap()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                                        .child(localized_material_label(spec.material)),
                                                )
                                        })),
                                ),
                        )
                        // 4. 主题强调色胶囊条（6 款现代宝石色）
                        .child(
                            h_dir()
                                .w_full()
                                .px(px(15.0))
                                .py(px(8.5))
                                .rounded(px(12.0))
                                .bg(card_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .shadow(pill_shadows(pal.dark))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(lucide_svg("palette", 14.0).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(i18n::t_or("", "全局主题强调色（点击实时预览）", "Accent Color (click to preview live)")),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .children(ACCENT_PRESETS.iter().map(|spec| {
                                            let active = ob_accent_canonical == spec.id;
                                            let aid = spec.id.to_string();
                                            let dot_color = crate::theme_bridge::calibrated_rgb(spec.swatch_hex);
                                            let tip_s = localized_accent_label(spec.id, spec.label_zh);
                                            div()
                                                .id(SharedString::from(format!("ob-acc-{}", spec.id)))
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
                                                .tooltip(move |w, cx| Tooltip::new(tip_s.clone()).build(w, cx))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.onboarding_accent = aid.clone();
                                                    this.set_appearance(this.dark, aid.clone(), window, cx);
                                                }))
                                                .child(div().size(px(18.0)).rounded(px(99.0)).bg(dot_color))
                                        }))
                                        .child(
                                            div()
                                                .when(rtl, |d| d.pr(px(4.0)))
                                                .when(!rtl, |d| d.pl(px(4.0)))
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(ob_accent_label),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
            // ── Step 4: 仪式感收尾（68px 强调色光环主徽章 + 居中大标题 + 4 条精致居中胶囊贴士）──
            _ => {
                let tips: &[(&str, &str, &str)] = &[
                    (
                        "square-check",
                        "可将「Tools3000 To Do」固定到任务栏独立使用，或一键无损导入 Microsoft To Do 历史清单",
                        "Pin Tools3000 To Do to the taskbar for standalone use, or migrate Microsoft To Do lists losslessly in one click",
                    ),
                    (
                        "zap",
                        "在「动作流与超级面板」自由串联截图、OCR、原位翻译替换与键盘/手势触发，打造专属效率流",
                        "Chain capture, OCR, in-place translation, and hotkey/gesture triggers in Workflows & Super Panel",
                    ),
                    (
                        "image",
                        "在「Picasa 看图器」一键设为默认看图工具；在任意应用键入 ;date 或 ;now 瞬间展开短语",
                        "Set Picasa Viewer as your default image viewer in one click, or type ;date / ;now anywhere to expand text snippets",
                    ),
                    (
                        "cloud",
                        "所有功能模块均可在「功能模块」或托盘随时单独开关（停用零占用），并支持三通道加密云备份",
                        "Toggle any module individually in Modules or tray (zero overhead when off) with encrypted multi-channel cloud backup",
                    ),
                ];
                v_flex()
                    .w_full()
                    .items_center()
                    .text_center()
                    // 标志性圆形微光主视觉徽章
                    .child(
                        div()
                            .size(px(82.0))
                            .rounded(px(99.0))
                            .bg(pal.accent_soft)
                            .mb(px(14.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .size(px(64.0))
                                    .rounded(px(99.0))
                                    .bg(pal.accent)
                                    .shadow(floating_shadows(pal.dark))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("sparkles", 28.0).text_color(pal.on_accent)),
                            ),
                    )
                    .child(gallery_header(
                        i18n::t_or("", "一切就绪，开始高效体验", "All Set — Ready to Boost Your Workflow"),
                        Some(i18n::t_or("", "掌握这 4 条开箱实用小贴士，让每天的桌面操作快人一步", "Four quick tips to get the most out of Tools3000 right away")),
                    ))
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(620.0))
                            .gap(px(9.0))
                            .children(tips.iter().map(|(ic, text_zh, text_en)| {
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(15.0))
                                    .py(px(10.5))
                                    .rounded(px(11.0))
                                    .bg(card_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .shadow(pill_shadows(pal.dark))
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(lucide_svg(ic, 15.5).flex_shrink_0().text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .line_height(crate::typography::spx(18.0))
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", text_zh, text_en)),
                                    )
                            })),
                    )
                    .into_any_element()
            }
        };

        div()
            .relative()
            .w_full()
            .h(px(596.0))
            .max_h(gpui_kit::relative(0.94))
            .flex()
            .flex_col()
            .overflow_hidden()
            // 1. 顶部温润径向氛围光晕层（底层非交互）
            .child(onboarding_top_ambient_glow(pal))
            // 2. 逻辑右上角（RTL 下左上角）悬浮极简「跳过引导」（终页已有主行动钮，自动隐藏）
            .when(step_idx + 1 < TOTAL_STEPS as usize, |root| {
                root.child(
                    div()
                        .absolute()
                        .top(px(14.0))
                        .when(rtl, |d| d.left(px(18.0)))
                        .when(!rtl, |d| d.right(px(18.0)))
                        .child(
                            std_button("ob-skip-btn", i18n::t_or("", "跳过引导", "Skip"), BTN_H_COMPACT)
                                .ghost()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.complete_onboarding_and_close(false, window, cx);
                                })),
                        ),
                )
            })
            // 3. 居中画廊主内容舞台（充裕四周留白）
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(26.0))
                    .pt(px(36.0))
                    .pb(px(10.0))
                    .items_center()
                    .justify_center()
                    .child(step_body),
            )
            // 4. 极简通透底部导航栏（无硬横切线、无多余灰字、Step 0 零灰掉死按钮）
            .child(
                h_dir()
                    .w_full()
                    .px(px(32.0))
                    .pt(px(8.0))
                    .pb(px(24.0))
                    .items_center()
                    .justify_between()
                    .child(
                        h_dir()
                            .gap(px(12.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .children((0..TOTAL_STEPS).map(|i| {
                                        let cur = (i as usize) == step_idx;
                                        div()
                                            .id(SharedString::from(format!("ob-dot-{i}")))
                                            .w(px(if cur { 24.0 } else { 8.0 }))
                                            .h(px(8.0))
                                            .rounded(px(99.0))
                                            .cursor_pointer()
                                            .bg(if cur { pal.accent } else { pal.border_strong })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.active_modal = Some(ActiveModal::Onboarding { step: i });
                                                cx.notify();
                                            }))
                                    })),
                            )
                            .child(
                                std_button(
                                    "ob-reset-micro-guides",
                                    i18n::tr_zh("重置全部首次微引导"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .icon(t3k_btn_icon("refresh-cw"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    crate::views::micro_guide::reset_all_micro_guides("settings");
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("已重置全部首次微引导，再次打开对应页面将重新提示"),
                                        false,
                                    ));
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .when(step_idx > 0, |row| {
                                row.child(
                                    std_button("ob-prev", i18n::t_or("", "上一步", "Back"), BTN_H_STANDARD)
                                        .ghost()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.active_modal = Some(ActiveModal::Onboarding {
                                                step: (step_idx - 1) as u8,
                                            });
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(if step_idx < (TOTAL_STEPS - 1) as usize {
                                h_dir()
                                    .id("ob-next")
                                    .h(px(34.0))
                                    .px(px(16.0))
                                    .rounded(px(9.0))
                                    .bg(pal.accent)
                                    .hover(move |s| s.opacity(0.90))
                                    .shadow(pill_shadows(pal.dark))
                                    .cursor_pointer()
                                    .items_center()
                                    .gap(px(5.0))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.active_modal = Some(ActiveModal::Onboarding {
                                            step: (step_idx + 1) as u8,
                                        });
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.on_accent)
                                            .child(i18n::t_or("", "下一步", "Next")),
                                    )
                                    .child(lucide_svg(icon_chevron_forward(), 14.5).text_color(pal.on_accent))
                                    .into_any_element()
                            } else {
                                h_dir()
                                    .id("ob-finish")
                                    .h(px(34.0))
                                    .px(px(18.0))
                                    .rounded(px(9.0))
                                    .bg(pal.accent)
                                    .hover(move |s| s.opacity(0.90))
                                    .shadow(pill_shadows(pal.dark))
                                    .cursor_pointer()
                                    .items_center()
                                    .gap(px(6.0))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.complete_onboarding_and_close(true, window, cx);
                                    }))
                                    .child(lucide_svg("check", 14.5).text_color(pal.on_accent))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.on_accent)
                                            .child(i18n::t_or("", "开始使用 Tools3000", "Start Using Tools3000")),
                                    )
                                    .into_any_element()
                            }),
                    ),
            )
    }

    pub(in crate::views::settings_view) fn open_onboarding_modal(&mut self, cx: &mut Context<Self>) {
        self.toast_text = None;
        self.onboarding_view_mode = self.view_mode;
        self.onboarding_theme = self.theme_mode.clone();
        self.onboarding_accent = normalize_accent_id(&self.accent).to_string();
        self.onboarding_material = self.surface_material;
        self.active_modal = Some(ActiveModal::Onboarding { step: 0 });
        cx.notify();
    }
}
