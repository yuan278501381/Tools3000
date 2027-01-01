use super::*;

/// 3D PBT 实体键帽单一事实源（SSOT）材质色彩令牌，自动适配深浅色与护眼暖纸表面材质
#[derive(Clone, Copy)]
struct PbtKeycapTokens {
    face_bg: Hsla,
    border_top_side: Hsla,
    wall_bottom: Hsla,
    text_col: Hsla,
    top_highlight: Hsla,
    contact_shadow: Hsla,
    ambient_shadow: Hsla,
    slot_well_bg: Hsla,
    slot_well_hover_bg: Hsla,
    slot_inset_shadow: Hsla,
}

fn pbt_keycap_tokens(pal: GpuiPalette) -> PbtKeycapTokens {
    if pal.dark {
        PbtKeycapTokens {
            face_bg: pal.keycap_face_bg,
            border_top_side: pal.keycap_border,
            wall_bottom: pal.keycap_wall_bottom,
            text_col: pal.keycap_text,
            top_highlight: hsla(0.0, 0.0, 1.0, 0.11),
            contact_shadow: hsla(0.0, 0.0, 0.0, 0.48),
            ambient_shadow: hsla(0.0, 0.0, 0.0, 0.34),
            slot_well_bg: pal.keycap_slot_bg,
            slot_well_hover_bg: pal.keycap_slot_hover_bg,
            slot_inset_shadow: hsla(0.0, 0.0, 0.0, 0.38),
        }
    } else {
        PbtKeycapTokens {
            face_bg: pal.keycap_face_bg,
            border_top_side: pal.keycap_border,
            wall_bottom: pal.keycap_wall_bottom,
            text_col: pal.keycap_text,
            top_highlight: hsla(0.0, 0.0, 1.0, 0.96),
            contact_shadow: hsla(0.0, 0.0, 0.0, 0.08),
            ambient_shadow: hsla(0.0, 0.0, 0.0, 0.06),
            slot_well_bg: pal.keycap_slot_bg,
            slot_well_hover_bg: pal.keycap_slot_hover_bg,
            slot_inset_shadow: hsla(0.0, 0.0, 0.0, 0.065),
        }
    }
}

/// 严谨切分组合键标记（支持 `"Alt+Shift+Space"`、`"Alt + Space"`、`"Ctrl++"`、`"+"` 等边界情况）
pub fn split_hotkey_tokens(combo: &str) -> Vec<&str> {
    let trimmed = combo.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed == "+" {
        return vec!["+"];
    }
    let mut parts: Vec<&str> = Vec::new();
    let mut rem = trimmed;
    while !rem.is_empty() {
        if rem == "+" {
            parts.push("+");
            break;
        }
        if let Some(pos) = rem.find('+') {
            let head = rem[..pos].trim();
            if !head.is_empty() {
                parts.push(head);
            }
            let rest = rem[pos + 1..].trim_start();
            if rest.is_empty() {
                break;
            }
            // 处理字面加号结尾（如 "Ctrl++" / "Ctrl+Shift++"）
            if rest == "+" {
                parts.push("+");
                break;
            }
            rem = rest;
        } else {
            let tail = rem.trim();
            if !tail.is_empty() {
                parts.push(tail);
            }
            break;
        }
    }
    parts
}

/// 实体 Windows 键盘键帽视觉表征（唯一事实源 SSOT）：
/// 底层配置/RPC 仍保留原始协议字符串（如 `Win+D` / `MediaPrev` / `Ctrl+Shift+Escape` / `Backspace`），
/// 表现层统一转换为人类低头看实体键盘 0.1 秒即可直觉辨识的印字与高精矢量图标，彻底消除代码感与认知负担。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeycapVisual {
    /// 纯矢量图标键帽（Windows 四格田字徽标、四向方向键、退格 ⌫、多媒体上一曲/下一曲/播放暂停/停止、音量三联）
    Icon(&'static str),
    /// 实体键盘标准印字规范化（Esc / Del / Ins / PgUp / PgDn / PrtSc / Caps / ScrLk / Ctrl / 双击 等）
    Text(&'static str),
    /// 原样直出（单字母 A~Z、数字 0~9、F1~F24、Home/End、LAlt/RCtrl、`{path}` 等）
    Verbatim,
}

/// 将任意按键协议 Token 归一为实体 Windows 键盘视觉表征（不区分大小写，零硬编码分散重复）
pub fn resolve_keycap_visual(raw_token: &str) -> KeycapVisual {
    let trimmed = raw_token.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        // Windows 田字格徽标键（显式区分左右侧别 LWin / RWin，泛用 Win 仍显示四格徽标）
        "lwin" => KeycapVisual::Text("LWin"),
        "rwin" => KeycapVisual::Text("RWin"),
        "win" | "windows" | "super" | "meta" => KeycapVisual::Icon("key-win"),
        // 实体四向方向键
        "up" | "arrowup" | "↑" => KeycapVisual::Icon("arrow-up"),
        "down" | "arrowdown" | "↓" => KeycapVisual::Icon("arrow-down"),
        "left" | "arrowleft" | "←" => KeycapVisual::Icon("arrow-left"),
        "right" | "arrowright" | "→" => KeycapVisual::Icon("arrow-right"),
        // 实体退格键（带 × 箭尾廓形，彻底告别晦涩缩写 Bksp）
        "backspace" | "bksp" | "back" | "⌫" => KeycapVisual::Icon("key-backspace"),
        // 实体多媒体键（彻底告别 MediaPrev / MediaNext / VolumeMute 等代码串）
        "mediaprev" | "mediaprevtrack" | "mediaprevioustrack" | "prevtrack" | "⏮" => {
            KeycapVisual::Icon("skip-back")
        }
        "medianext" | "medianexttrack" | "nexttrack" | "⏭" => KeycapVisual::Icon("skip-forward"),
        "mediaplaypause" | "playpause" | "⏯" => KeycapVisual::Icon("key-play-pause"),
        "mediastop" | "⏹" => KeycapVisual::Icon("key-stop"),
        "volumemute" | "mute" => KeycapVisual::Icon("volume-x"),
        "volumedown" => KeycapVisual::Icon("volume-1"),
        "volumeup" => KeycapVisual::Icon("volume-2"),
        // 实体键盘通用标准印字
        "escape" | "esc" => KeycapVisual::Text("Esc"),
        "delete" | "del" => KeycapVisual::Text("Del"),
        "insert" | "ins" => KeycapVisual::Text("Ins"),
        "pageup" | "page up" | "pgup" | "prior" => KeycapVisual::Text("PgUp"),
        "pagedown" | "page down" | "pgdn" | "next" => KeycapVisual::Text("PgDn"),
        "printscreen" | "print screen" | "prtscn" | "prtsc" | "snapshot" => {
            KeycapVisual::Text("PrtSc")
        }
        "control" | "ctrl" => KeycapVisual::Text("Ctrl"),
        "lctrl" | "lcontrol" => KeycapVisual::Text("LCtrl"),
        "rctrl" | "rcontrol" => KeycapVisual::Text("RCtrl"),
        "alt" | "option" => KeycapVisual::Text("Alt"),
        "lalt" | "loption" => KeycapVisual::Text("LAlt"),
        "ralt" | "roption" | "altgr" => KeycapVisual::Text("RAlt"),
        "shift" => KeycapVisual::Text("Shift"),
        "lshift" => KeycapVisual::Text("LShift"),
        "rshift" => KeycapVisual::Text("RShift"),
        "capslock" | "caps lock" | "caps" => KeycapVisual::Text("Caps"),
        "scrolllock" | "scroll lock" | "scrlk" => KeycapVisual::Text("ScrLk"),
        "numlock" | "num lock" => KeycapVisual::Text("NumLock"),
        "return" | "enter" | "↵" => KeycapVisual::Text("Enter"),
        "space" | "spacebar" => KeycapVisual::Text("Space"),
        "tab" => KeycapVisual::Text("Tab"),
        "home" => KeycapVisual::Text("Home"),
        "end" => KeycapVisual::Text("End"),
        "pause" => KeycapVisual::Text("Pause"),
        "apps" | "menu" => KeycapVisual::Text("Menu"),
        "backquote" | "grave" => KeycapVisual::Text("`"),
        "double" => KeycapVisual::Text("双击"),
        "mousemiddle" | "middleclick" | "mbutton" | "midclick" => KeycapVisual::Text("鼠标中键"),
        "mousex1" | "xbutton1" | "mouseback" | "x1" | "side1" => KeycapVisual::Text("侧键 1"),
        "mousex2" | "xbutton2" | "mouseforward" | "x2" | "side2" => KeycapVisual::Text("侧键 2"),
        _ => KeycapVisual::Verbatim,
    }
}

/// 纯文本场景下的实体按键符号规范化（用于提示文案、搜索或测试输出）
#[cfg(test)]
pub fn format_keycap_text_token(raw_token: &str) -> String {
    let trimmed = raw_token.trim();
    match resolve_keycap_visual(trimmed) {
        KeycapVisual::Icon("key-win") => "Win".to_string(),
        KeycapVisual::Icon("arrow-up") => "↑".to_string(),
        KeycapVisual::Icon("arrow-down") => "↓".to_string(),
        KeycapVisual::Icon("arrow-left") => "←".to_string(),
        KeycapVisual::Icon("arrow-right") => "→".to_string(),
        KeycapVisual::Icon("key-backspace") => "⌫".to_string(),
        KeycapVisual::Icon("skip-back") => "⏮".to_string(),
        KeycapVisual::Icon("skip-forward") => "⏭".to_string(),
        KeycapVisual::Icon("key-play-pause") => "⏯".to_string(),
        KeycapVisual::Icon("key-stop") => "⏹".to_string(),
        KeycapVisual::Icon("volume-x") => i18n::t_or_str("", "静音", "Mute"),
        KeycapVisual::Icon("volume-1") => i18n::t_or_str("", "音量-", "Vol-"),
        KeycapVisual::Icon("volume-2") => i18n::t_or_str("", "音量+", "Vol+"),
        KeycapVisual::Icon(_) => trimmed.to_string(),
        KeycapVisual::Text("双击") => i18n::t_or_str("", "双击", "Double"),
        KeycapVisual::Text("鼠标中键") => i18n::t_or_str("", "鼠标中键", "Middle Click"),
        KeycapVisual::Text("侧键 1") => i18n::t_or_str("", "侧键 1", "Mouse X1"),
        KeycapVisual::Text("侧键 2") => i18n::t_or_str("", "侧键 2", "Mouse X2"),
        KeycapVisual::Text(lbl) => lbl.to_string(),
        KeycapVisual::Verbatim => trimmed.to_string(),
    }
}

/// 按统一实体键盘规范渲染单颗键帽内部字形或矢量图标（供所有键帽/菜单提示复用；RTL 下对拉丁/符号键名自动 BiDi 隔离）
fn render_keycap_glyph(
    raw_token: &str,
    icon_px: f32,
    text_px: f32,
    mono_font: SharedString,
    weight: FontWeight,
    color: Hsla,
) -> AnyElement {
    let scaled_text = fpx(text_px.max(TYPE_CAPTION));
    match resolve_keycap_visual(raw_token) {
        KeycapVisual::Icon(icon_name) => {
            let eff_px = if icon_name == "key-win" {
                scale_dim((icon_px - 1.2).max(10.0))
            } else {
                scale_dim(icon_px)
            };
            lucide_svg(icon_name, eff_px)
                .text_color(color)
                .into_any_element()
        }
        KeycapVisual::Text(lbl) => {
            let rendered = if lbl == "双击" {
                i18n::tr_zh("双击")
            } else if lbl == "鼠标中键" {
                i18n::t_or("", "鼠标中键", "Middle Click")
            } else if lbl == "侧键 1" {
                i18n::t_or("", "侧键 1", "Mouse X1")
            } else if lbl == "侧键 2" {
                i18n::t_or("", "侧键 2", "Mouse X2")
            } else {
                ltr_isolate(lbl)
            };
            div()
                .font_family(mono_font)
                .text_size(scaled_text)
                .font_weight(weight)
                .text_color(color)
                .whitespace_nowrap()
                .child(rendered)
                .into_any_element()
        }
        KeycapVisual::Verbatim => div()
            .font_family(mono_font)
            .text_size(scaled_text)
            .font_weight(weight)
            .text_color(color)
            .whitespace_nowrap()
            .child(ltr_isolate(raw_token.trim()))
            .into_any_element(),
    }
}

/// 统一微晶等宽代码胶囊 (`<CodeBadge />`)：
/// 专用于路径、进程名、类名、命令参数与快捷键标记，强制使用等宽字体 + UAX #9 LRI..PDI 隔离，
/// 确保阿拉伯语等 RTL 环境下 `C:\Users\...`、`explorer.exe`、`Ctrl+Shift+A` 绝不倒序乱排。
pub fn code_badge(text: impl AsRef<str>, pal: GpuiPalette) -> Div {
    div()
        .px(spx(7.0))
        .py(spx(2.0))
        .flex_shrink_0()
        .rounded(spx(R_CHIP))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.border_hairline)
        .font_family(cached_mono_font_family())
        .text_size(fpx(TYPE_CAPTION))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text_primary)
        .whitespace_nowrap()
        .child(ltr_isolate(text.as_ref()))
}

/// 全局标准 3D PBT 实体单键帽（瓷白/曜石键面 + 2.5px 立体厚底键壁 + 顶缘内高光 + 贴地柔影 + 实体键盘矢量/印字）
pub fn kbd_cap(text: impl Into<String>, pal: GpuiPalette) -> Div {
    let label = text.into();
    let tok = pbt_keycap_tokens(pal);
    let is_icon = matches!(resolve_keycap_visual(&label), KeycapVisual::Icon(_));
    div()
        .h(spx(24.0))
        .min_w(spx(26.0))
        .px(spx(if is_icon { 6.5 } else { 7.5 }))
        .pb(px(1.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(spx(6.0))
        .bg(tok.face_bg)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_b(px(2.5))
        .border_color(tok.border_top_side)
        .shadow(vec![
            BoxShadow {
                color: tok.top_highlight,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
            BoxShadow {
                color: tok.wall_bottom,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: tok.contact_shadow,
                offset: point(px(0.0), px(1.5)),
                blur_radius: px(1.5),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: tok.ambient_shadow,
                offset: point(px(0.0), px(2.5)),
                blur_radius: px(4.5),
                spread_radius: px(-1.0),
                inset: false,
            },
        ])
        .child(render_keycap_glyph(
            &label,
            13.2,
            TYPE_CAPTION,
            cached_mono_font_family(),
            FontWeight::SEMIBOLD,
            tok.text_col,
        ))
}

/// 精致紧凑型 3D PBT 实体单键帽（专供托盘菜单、手势表、触发角快捷组合、搜索/设置底部状态栏等紧致行）
pub fn kbd_cap_compact(text: impl Into<String>, pal: GpuiPalette) -> Div {
    let label = text.into();
    let tok = pbt_keycap_tokens(pal);
    let is_icon = matches!(resolve_keycap_visual(&label), KeycapVisual::Icon(_));
    div()
        .h(spx(21.0))
        .min_w(spx(22.0))
        .px(spx(if is_icon { 5.0 } else { 5.5 }))
        .pb(px(0.5))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(spx(5.0))
        .bg(tok.face_bg)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_b(px(2.0))
        .border_color(tok.border_top_side)
        .shadow(vec![
            BoxShadow {
                color: tok.top_highlight,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
            BoxShadow {
                color: tok.wall_bottom,
                offset: point(px(0.0), px(0.8)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: tok.contact_shadow,
                offset: point(px(0.0), px(1.2)),
                blur_radius: px(1.5),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: tok.ambient_shadow,
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(3.5),
                spread_radius: px(-0.8),
                inset: false,
            },
        ])
        .child(render_keycap_glyph(
            &label,
            12.0,
            TYPE_CAPTION,
            cached_mono_font_family(),
            FontWeight::SEMIBOLD,
            tok.text_col,
        ))
}

/// 全局标准 3D PBT 组合键帽组（自动拆分为独立实体键帽并以轻盈等宽 `+` 串联，严格保持物理 LTR 顺序）
pub fn kbd_combo(combo: &str, pal: GpuiPalette) -> Div {
    let parts = split_hotkey_tokens(combo);
    if parts.is_empty() {
        return div()
            .text_size(fpx(TYPE_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text_muted)
            .whitespace_nowrap()
            .child(i18n::t_or("hotkey.unbound", "未绑定", "Unbound"));
    }
    let mut row = h_flex().py(px(1.5)).gap(spx(4.0)).items_center().flex_shrink_0();
    for (idx, part) in parts.into_iter().enumerate() {
        if idx > 0 {
            row = row.child(
                div()
                    .font_family(cached_mono_font_family())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child("+"),
            );
        }
        row = row.child(kbd_cap(part, pal));
    }
    row
}

/// 紧凑型 3D PBT 组合键帽组（专供托盘菜单与底部微操作栏，自动拆分并以轻盈 `+` 连接）
pub fn kbd_combo_compact(combo: &str, pal: GpuiPalette) -> Div {
    let parts = split_hotkey_tokens(combo);
    if parts.is_empty() {
        return div();
    }
    let mut row = h_flex().py(px(1.5)).gap(spx(3.0)).items_center().flex_shrink_0();
    for (idx, part) in parts.into_iter().enumerate() {
        if idx > 0 {
            row = row.child(
                div()
                    .font_family(cached_mono_font_family())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child("+"),
            );
        }
        row = row.child(kbd_cap_compact(part, pal));
    }
    row
}

/// 右键上下文菜单轻盈快捷键提示（对标 WinUI 3 / macOS 菜单：零挤压左侧文案，同步支持实体键盘矢量图标与印字）
pub fn menu_shortcut_hint(combo: &str, pal: GpuiPalette) -> Div {
    let parts = split_hotkey_tokens(combo);
    if parts.is_empty() {
        return div();
    }
    let mono = cached_mono_font_family();
    let mut row = h_flex()
        .flex_shrink_0()
        .when(!is_rtl(), |d| d.pl(spx(10.0)))
        .when(is_rtl(), |d| d.pr(spx(10.0)))
        .gap(spx(2.5))
        .items_center();
    for (idx, part) in parts.into_iter().enumerate() {
        if idx > 0 {
            row = row.child(
                div()
                    .font_family(mono.clone())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child("+"),
            );
        }
        row = row.child(render_keycap_glyph(
            part,
            12.0,
            TYPE_CAPTION,
            mono.clone(),
            FontWeight::MEDIUM,
            pal.text_muted,
        ));
    }
    row
}

/// 机械键盘内凹定位板录制槽（内容自适应宽度：紧贴内部 3D 实体键帽或提示文案自动伸缩，零多余空白）
/// 34px 高 + 8.5px 同心外圆角 + 6.5px 紧致内边距，与 24px/6px 圆角 3D PBT 键帽构成完美同心贴合比例。
pub fn hotkey_recorder_slot(
    id: impl Into<ElementId>,
    is_recording: bool,
    has_conflict: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let tok = pbt_keycap_tokens(pal);
    let bg = if is_recording {
        pal.accent_soft
    } else {
        tok.slot_well_bg
    };
    let border = if is_recording {
        pal.accent
    } else if has_conflict {
        pal.danger
    } else {
        pal.border_subtle
    };
    let shadows = if is_recording {
        vec![BoxShadow {
            color: hex_alpha(pal.accent_hex, if pal.dark { 0x42 } else { 0x26 }),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(2.0),
            inset: false,
        }]
    } else if has_conflict {
        vec![BoxShadow {
            color: hex_alpha(0xE11D48, if pal.dark { 0x38 } else { 0x22 }),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.5),
            inset: false,
        }]
    } else {
        vec![BoxShadow {
            color: tok.slot_inset_shadow,
            offset: point(px(0.0), px(1.2)),
            blur_radius: px(2.5),
            spread_radius: px(0.0),
            inset: true,
        }]
    };
    let hover_bg = if is_recording {
        pal.accent_soft
    } else {
        tok.slot_well_hover_bg
    };

    div()
        .id(id)
        .h(spx(34.0))
        .min_w(spx(38.0))
        .px(spx(6.5))
        .rounded(spx(8.5))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(bg)
        .border_1()
        .border_color(border)
        .shadow(shadows)
        .hover(move |s| s.bg(hover_bg).border_color(pal.accent))
}

/// 录制槽内统一等待按键提示（键盘矢量图标 + 主色加粗提示文案 + 自适应水平内边距，自动接入多语言与 RTL）
pub fn hotkey_recording_prompt(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    let raw: SharedString = text.into();
    let localized = i18n::tr_zh(raw.as_ref());
    h_dir()
        .px(spx(4.5))
        .gap(spx(6.0))
        .items_center()
        .child(lucide_svg("keyboard", scale_dim(13.5)).text_color(pal.accent_text))
        .child(
            div()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.accent_text)
                .whitespace_nowrap()
                .child(localized),
        )
}

/// 录制槽内统一未绑定占位提示（自适应水平内边距，紧贴文案无多余留白，自动接入多语言）
pub fn hotkey_empty_prompt(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    let raw: SharedString = text.into();
    let localized = i18n::tr_zh(raw.as_ref());
    div()
        .px(spx(4.5))
        .text_size(fpx(TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_muted)
        .whitespace_nowrap()
        .child(localized)
}

/// 快捷键总览页右侧「避让应用」操作轨固定宽度（保证空态 26px 幽灵盾牌与已配置态柔和微胶囊均不偏移 47 行键帽右边缘）
pub const HOTKEY_EXCLUSION_RAIL_WIDTH_PX: f32 = 38.0;

/// 生成热键避让应用触发器的精准 Tooltip 文案（纯函数，支持预览前 3 个已避让进程名）
pub fn format_hotkey_exclusion_tooltip(excluded_apps: &[String]) -> SharedString {
    if excluded_apps.is_empty() {
        return i18n::t_or(
            "hotkey.exclusionEmptyTip",
            "设置此热键的避让应用（在指定软件内自动让出）",
            "Set app exclusions for this shortcut (yields automatically in selected apps)",
        );
    }
    let preview = if excluded_apps.len() <= 3 {
        excluded_apps.join(", ")
    } else {
        format!("{} ...", excluded_apps[..3].join(", "))
    };
    let count_s = excluded_apps.len().to_string();
    let tpl = i18n::t_or_str(
        "hotkey.exclusionConfiguredTip",
        "已避让 {{count}} 个应用：{{apps}}（点击编辑）",
        "Excluded in {{count}} app(s): {{apps}} (click to edit)",
    );
    SharedString::from(
        tpl.replace("{{count}}", &count_s)
            .replace("{{apps}}", &preview),
    )
}

/// 热键应用避让触发器（方案 B · VS Code / Notion 极简列表流，全站单一事实源）：
/// - 未配置避让（空态）：平时完全隐身（`.invisible()`，零噪点），仅在整行 `row_group` 悬停时显现为
///   26x26 无框无底幽灵盾牌图标（与右侧清空按钮视觉重量 1:1 对称，绝不推动键帽）；
/// - 已配置避让（count > 0）：常驻克制柔和的淡强调色微胶囊（盾牌图标 + 数量），悬停即预览避让进程名单。
pub fn hotkey_exclusion_trigger(
    id: impl Into<ElementId>,
    row_group: SharedString,
    excluded_apps: &[String],
    pal: GpuiPalette,
) -> Stateful<Div> {
    let tip = format_hotkey_exclusion_tooltip(excluded_apps);
    if excluded_apps.is_empty() {
        div()
            .id(id)
            .size(spx(26.0))
            .flex_shrink_0()
            .rounded(spx(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .invisible()
            .group_hover(row_group, |s| s.visible())
            .text_color(pal.text_muted)
            .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            .child(lucide_svg("shield", scale_dim(13.5)).text_color(pal.text_muted))
    } else {
        let count_str = excluded_apps.len().to_string();
        h_dir()
            .id(id)
            .h(spx(24.0))
            .px(spx(8.0))
            .flex_shrink_0()
            .rounded(px(999.0))
            .items_center()
            .justify_center()
            .gap(spx(3.5))
            .cursor_pointer()
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.accent_border)
            .hover(move |s| s.bg(pal.accent_soft))
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            .child(lucide_svg("shield", scale_dim(12.0)).text_color(pal.accent_text))
            .child(
                div()
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.accent_text)
                    .tabular_nums()
                    .whitespace_nowrap()
                    .child(count_str),
            )
    }
}

/// 将快捷键字符串统一规范为宽敞舒展的物理键帽文本（如 `"Ctrl+Shift+Escape"` -> `"Ctrl + Shift + Esc"`）
#[cfg(test)]
pub fn format_display_keycap_combo(raw: &str) -> String {
    let parts = split_hotkey_tokens(raw);
    if parts.is_empty() {
        String::new()
    } else {
        parts
            .into_iter()
            .map(format_keycap_text_token)
            .collect::<Vec<_>>()
            .join(" + ")
    }
}

/// 逼真 3D 实体机械键帽（高定连贯胶囊或独立实体图标混排，专为新手引导快捷键矩阵打造，共享全站实体键帽语义引擎）
pub fn physical_keycap(combo: &str, mono_font: SharedString, pal: GpuiPalette) -> Div {
    let parts = split_hotkey_tokens(combo);
    if parts.is_empty() {
        return div()
            .px(spx(9.0))
            .py(spx(3.0))
            .rounded(spx(6.5))
            .bg(pal.control_track)
            .border_1()
            .border_color(pal.border_hairline)
            .text_size(fpx(TYPE_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text_muted)
            .whitespace_nowrap()
            .child(i18n::t_or("hotkey.unbound", "未绑定", "Unbound"));
    }

    let tok = pbt_keycap_tokens(pal);
    let mut inner = h_flex().gap(spx(4.5)).items_center();
    for (idx, part) in parts.into_iter().enumerate() {
        if idx > 0 {
            inner = inner.child(
                div()
                    .font_family(mono_font.clone())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child("+"),
            );
        }
        inner = inner.child(render_keycap_glyph(
            part,
            13.2,
            TYPE_CAPTION,
            mono_font.clone(),
            FontWeight::SEMIBOLD,
            tok.text_col,
        ));
    }

    div()
        .h(spx(27.0))
        .min_w(spx(32.0))
        .px(spx(10.0))
        .pb(px(1.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(spx(7.0))
        .bg(tok.face_bg)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_b(px(2.5))
        .border_color(tok.border_top_side)
        .child(inner)
        .shadow(vec![
            BoxShadow {
                color: tok.top_highlight,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
            BoxShadow {
                color: tok.wall_bottom,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: tok.contact_shadow,
                offset: point(px(0.0), px(1.5)),
                blur_radius: px(1.5),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: tok.ambient_shadow,
                offset: point(px(0.0), px(3.0)),
                blur_radius: px(6.0),
                spread_radius: px(-1.0),
                inset: false,
            },
        ])
}

/// 迷你 3D 实体语法键帽（用于底部搜索前缀速查条：`app:` / `bm:` / `cmd:` / `content:` / `Space`）
pub fn physical_syntax_keycap(
    token: &str,
    accented: bool,
    mono_font: SharedString,
    pal: GpuiPalette,
) -> Div {
    let face_bg = if accented {
        pal.accent_soft
    } else if pal.dark {
        Hsla::from(rgb(0x252A38))
    } else {
        Hsla::from(rgb(0xFFFFFF))
    };
    let border_col = if accented {
        pal.accent_border
    } else if pal.dark {
        Hsla::from(rgb(0x3B4357))
    } else {
        Hsla::from(rgb(0xD6DCE8))
    };
    let text_col = if accented {
        pal.text_primary
    } else {
        pal.accent_text
    };
    div()
        .h(spx(23.0))
        .px(spx(7.5))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(spx(6.0))
        .bg(face_bg)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_b(px(2.0))
        .border_color(border_col)
        .shadow(vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if pal.dark { 0.32 } else { 0.07 }),
            offset: point(px(0.0), px(1.5)),
            blur_radius: px(2.5),
            spread_radius: px(0.0),
            inset: false,
        }])
        .child(
            div()
                .font_family(mono_font)
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text_col)
                .whitespace_nowrap()
                .child(ltr_isolate(token)),
        )
}
