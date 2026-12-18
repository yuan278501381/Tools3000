// ─────────────────────────────────────────────────────────────────────────────
// settings_media/capture_toolbar.rs — 截图工具栏所见即所得定制器（拖拽排序 / 显隐 / 3 预设）
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 截图界面内 5 项动作默认快捷键（对齐 src/capture/CaptureShortcutPolicy.h）
pub(super) const DEFAULT_CAPTURE_ACTION_SHORTCUTS: &[(&str, &str, &str, &str)] = &[
    ("shortcutPin", "cap-sc-pin", "贴图到屏幕", "Ctrl+T"),
    ("shortcutOcr", "cap-sc-ocr", "提取文字 (OCR)", "Ctrl+O"),
    ("shortcutTranslate", "cap-sc-translate", "原位翻译", "Ctrl+Shift+T"),
    ("shortcutQrCode", "cap-sc-qrcode", "识别二维码", "Ctrl+Q"),
    ("shortcutScrollCapture", "cap-sc-scroll", "滚动长截图", "Ctrl+L"),
];

/// 判断指定内联录键目标是否支持绑定鼠标按键（中键 / 侧键 X1 / 侧键 X2；对齐 C++ CaptureShortcutPolicy.h 5 项截图动作）
pub(in crate::views::settings_view) fn inline_hotkey_allows_mouse_button(target: &str) -> bool {
    target.starts_with("setting:cap-sc-")
}

/// 将处于录制态的鼠标中键/侧键点击按当前修饰键规范化为后端兼容字符串（如 `MouseMiddle` / `MouseX1` / `Ctrl+MouseX2`）
pub(in crate::views::settings_view) fn format_inline_mouse_button_shortcut(
    target: &str,
    button: gpui_kit::MouseButton,
    mods: gpui_kit::Modifiers,
) -> Option<String> {
    if !inline_hotkey_allows_mouse_button(target) {
        return None;
    }
    let btn_token = match button {
        gpui_kit::MouseButton::Middle => "MouseMiddle",
        gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back) => "MouseX1",
        gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Forward) => "MouseX2",
        _ => return None,
    };
    let mut parts: Vec<&'static str> = Vec::with_capacity(5);
    if mods.control {
        parts.push("Ctrl");
    }
    if mods.alt {
        parts.push("Alt");
    }
    if mods.shift {
        parts.push("Shift");
    }
    if mods.platform {
        parts.push("Win");
    }
    parts.push(btn_token);
    Some(parts.join("+"))
}

/// 判断给定规范化键名在全局模式下是否允许无 Ctrl/Alt/Win 主修饰键（1:1 对齐 C++ HotkeyDef::isSafe()）
pub(in crate::views::settings_view) fn is_safe_solo_global_key_token(key_token: &str) -> bool {
    if key_token
        .strip_prefix('F')
        .and_then(|s| s.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n))
    {
        return true;
    }
    matches!(
        key_token,
        "PrintScreen"
            | "Pause"
            | "ScrollLock"
            | "Num*"
            | "Num+"
            | "Num-"
            | "Num/"
            | "Num."
            | "VolumeMute"
            | "VolumeDown"
            | "VolumeUp"
            | "MediaNext"
            | "MediaPrev"
            | "MediaStop"
            | "MediaPlayPause"
    )
}

/// 若截图内 5 项动作快捷键与截图内置默认单键/组合键重叠，返回温和覆盖提示（不阻断，优先响应自定义动作）
pub(in crate::views::settings_view) fn capture_action_builtin_override_hint(
    combo: &str,
) -> Option<(&'static str, &'static str)> {
    match combo.trim().to_ascii_uppercase().as_str() {
        "C" | "K" | "I" => Some(("取色复制", "Color Picker")),
        "T" => Some(("文字标注工具", "Text Tool")),
        "O" => Some(("椭圆标注工具", "Ellipse Tool")),
        "Q" => Some(("箭头标注工具", "Arrow Tool")),
        "N" => Some(("序号标注工具", "Number Tool")),
        "R" => Some(("矩形标注工具", "Rectangle Tool")),
        "B" => Some(("美化外壳开关", "Beauty Shell")),
        "E" => Some(("标注橡皮擦", "Eraser Tool")),
        "M" => Some(("马赛克/模糊", "Mosaic / Blur")),
        "G" => Some(("荧光笔工具", "Highlighter")),
        "W" | "A" | "S" | "D" => Some(("1px 选区微调", "1px Nudge")),
        "ENTER" => Some(("确认完成截图", "Confirm Capture")),
        "SPACE" => Some(("平移选区", "Pan Selection")),
        "CTRL+C" => Some(("复制选区", "Copy Selection")),
        "CTRL+S" => Some(("另存选区", "Save Selection")),
        "CTRL+Z" => Some(("撤销标注", "Undo Markup")),
        "CTRL+A" => Some(("全屏选区", "Select Full Screen")),
        _ => None,
    }
}

/// 生成内联录键完成后的提示 Toast 文案（兼容 Ctrl+Space 接管与截图内置键温和覆盖说明）
pub(in crate::views::settings_view) fn format_inline_recorded_toast(
    target: &str,
    combo: &str,
) -> String {
    if combo.is_empty() {
        return i18n::t_or_str("", "已清空快捷键绑定", "Cleared shortcut binding");
    }
    if combo.eq_ignore_ascii_case("Ctrl+Space") {
        return fmt_bilingual(
            "已录制快捷键：{{combo}}（将由底层钩子接管系统默认中英文切换键）",
            "Recorded shortcut: {{combo}} (system IME toggle overridden by low-level hook)",
            &[("combo", combo)],
        );
    }
    if inline_hotkey_allows_mouse_button(target) {
        if let Some((zh_builtin, en_builtin)) = capture_action_builtin_override_hint(combo) {
            let builtin = i18n::t_or_str("", zh_builtin, en_builtin);
            return fmt_bilingual(
                "已录制快捷键：{{combo}}（截图内将优先触发此动作，覆盖默认「{{builtin}}」）",
                "Recorded shortcut: {{combo}} (prioritized over built-in \"{{builtin}}\" inside capture)",
                &[("combo", combo), ("builtin", builtin.as_str())],
            );
        }
    }
    fmt_bilingual(
        "已录制快捷键：{{combo}}",
        "Recorded shortcut: {{combo}}",
        &[("combo", combo)],
    )
}

impl SettingsAppView {
    /// 捕获截图内 5 项动作快捷键录制态下的鼠标中键与侧键 X1/X2 按下事件（Issue #295 / #302）
    pub(in crate::views::settings_view) fn handle_inline_mouse_shortcut_down(
        &mut self,
        ev: &gpui_kit::MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.inline_hotkey_target.clone() else {
            return;
        };
        if let Some(combo) = format_inline_mouse_button_shortcut(&target, ev.button, ev.modifiers) {
            cx.stop_propagation();
            self.finish_inline_hotkey_recording(&target, &combo, cx);
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 截图工具栏「可视化所见即所得定制工作台」单一事实源（1:1 对齐后端 toolbarOrder / toolbarHidden）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CaptureToolbarGroup {
    Annotate,
    History,
    Tools,
    Deliver,
}

impl CaptureToolbarGroup {
    pub(super) fn localized_label(self) -> SharedString {
        match self {
            Self::Annotate => i18n::t_or("capture.toolbarCustomizer.groupAnnotate", "标注", "Annotate"),
            Self::History => i18n::t_or("capture.toolbarCustomizer.groupHistory", "操作", "Edit"),
            Self::Tools => i18n::t_or("capture.toolbarCustomizer.groupTools", "能力", "Tools"),
            Self::Deliver => i18n::t_or("capture.toolbarCustomizer.groupDeliver", "交付", "Deliver"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CaptureToolbarItemSpec {
    pub id: &'static str,
    pub icon: &'static str,
    pub group: CaptureToolbarGroup,
    pub i18n_key: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
}

impl CaptureToolbarItemSpec {
    pub(super) fn localized_label(&self) -> String {
        i18n::t_or_str(self.i18n_key, self.label_zh, self.label_en)
    }
}

/// 权威 20 项截图悬浮工具栏按钮清单（与 C++ 后端 `toolbarOrder` / `toolbarHidden` 1:1 逐字一致，全部图标已校验内嵌于 assets_icons.rs）
pub(super) const CAPTURE_TOOLBAR_ITEMS: &[CaptureToolbarItemSpec] = &[
    CaptureToolbarItemSpec {
        id: "shape",
        icon: "box",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.shape",
        label_zh: "形状（矩形/椭圆/直线/聚光灯）",
        label_en: "Shapes (Rect/Ellipse/Line/Spotlight)",
    },
    CaptureToolbarItemSpec {
        id: "pen",
        icon: "pencil",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.pen",
        label_zh: "画笔 / 荧光笔",
        label_en: "Pen / Highlighter",
    },
    CaptureToolbarItemSpec {
        id: "arrow",
        icon: "arrow-up-right",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.arrow",
        label_zh: "箭头",
        label_en: "Arrow",
    },
    CaptureToolbarItemSpec {
        id: "text",
        icon: "type",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.text",
        label_zh: "文字",
        label_en: "Text",
    },
    CaptureToolbarItemSpec {
        id: "number",
        icon: "list-ordered",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.number",
        label_zh: "序号",
        label_en: "Step Number",
    },
    CaptureToolbarItemSpec {
        id: "magnifier",
        icon: "search",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.magnifier",
        label_zh: "放大镜",
        label_en: "Magnifier",
    },
    CaptureToolbarItemSpec {
        id: "mosaic",
        icon: "grid-2x2",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.mosaic",
        label_zh: "马赛克 / 高斯模糊",
        label_en: "Mosaic / Blur",
    },
    CaptureToolbarItemSpec {
        id: "inpaint",
        icon: "sparkles",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.inpaint",
        label_zh: "AI 智能消除",
        label_en: "AI Inpaint",
    },
    CaptureToolbarItemSpec {
        id: "eraser",
        icon: "scissors",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.eraser",
        label_zh: "标注橡皮擦",
        label_en: "Eraser",
    },
    CaptureToolbarItemSpec {
        id: "undo",
        icon: "undo-2",
        group: CaptureToolbarGroup::History,
        i18n_key: "capture.toolbarCustomizer.items.undo",
        label_zh: "撤销",
        label_en: "Undo",
    },
    CaptureToolbarItemSpec {
        id: "redo",
        icon: "rotate-cw",
        group: CaptureToolbarGroup::History,
        i18n_key: "capture.toolbarCustomizer.items.redo",
        label_zh: "重做",
        label_en: "Redo",
    },
    CaptureToolbarItemSpec {
        id: "ocr",
        icon: "scan-text",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.ocr",
        label_zh: "提取文字 (OCR)",
        label_en: "Extract Text (OCR)",
    },
    CaptureToolbarItemSpec {
        id: "translate",
        icon: "globe",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.translate",
        label_zh: "原位翻译",
        label_en: "In-Place Translate",
    },
    CaptureToolbarItemSpec {
        id: "qrcode",
        icon: "layout-grid",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.qrcode",
        label_zh: "识别二维码",
        label_en: "QR Code Scanner",
    },
    CaptureToolbarItemSpec {
        id: "pin",
        icon: "pin",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.pin",
        label_zh: "贴图置顶",
        label_en: "Pin to Screen",
    },
    CaptureToolbarItemSpec {
        id: "scroll",
        icon: "arrow-up-down",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.scroll",
        label_zh: "滚动长截图",
        label_en: "Scrolling Capture",
    },
    CaptureToolbarItemSpec {
        id: "record",
        icon: "video",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.record",
        label_zh: "录制区域",
        label_en: "Record Region",
    },
    CaptureToolbarItemSpec {
        id: "beauty",
        icon: "palette",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.beauty",
        label_zh: "美化外壳",
        label_en: "Beautify Frame",
    },
    CaptureToolbarItemSpec {
        id: "copy",
        icon: "copy",
        group: CaptureToolbarGroup::Deliver,
        i18n_key: "capture.toolbarCustomizer.items.copy",
        label_zh: "复制",
        label_en: "Copy",
    },
    CaptureToolbarItemSpec {
        id: "save",
        icon: "download",
        group: CaptureToolbarGroup::Deliver,
        i18n_key: "capture.toolbarCustomizer.items.save",
        label_zh: "另存为",
        label_en: "Save As",
    },
];

#[derive(Debug, Clone, Copy)]
pub(super) struct CaptureToolbarPreset {
    pub id: &'static str,
    pub i18n_key: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub hidden: &'static [&'static str],
}

impl CaptureToolbarPreset {
    pub(super) fn localized_label(&self) -> String {
        i18n::t_or_str(self.i18n_key, self.label_zh, self.label_en)
    }
}

/// 3 套一键场景预设
pub(super) const CAPTURE_TOOLBAR_PRESETS: &[CaptureToolbarPreset] = &[
    CaptureToolbarPreset {
        id: "full",
        i18n_key: "capture.toolbarCustomizer.presetFull",
        label_zh: "全功能（默认）",
        label_en: "Full (Default)",
        hidden: &[],
    },
    CaptureToolbarPreset {
        id: "annotate_lite",
        i18n_key: "capture.toolbarCustomizer.presetAnnotateLite",
        label_zh: "标注精简",
        label_en: "Clean Annotate",
        hidden: &["magnifier", "inpaint", "qrcode", "scroll", "record", "beauty"],
    },
    CaptureToolbarPreset {
        id: "minimal",
        i18n_key: "capture.toolbarCustomizer.presetMinimal",
        label_zh: "极简快截",
        label_en: "Minimal Fast",
        hidden: &[
            "number",
            "magnifier",
            "inpaint",
            "eraser",
            "redo",
            "translate",
            "qrcode",
            "scroll",
            "record",
            "beauty",
        ],
    },
];

pub(super) const CAPTURE_TOOLBAR_ROW_H: f32 = 38.0;
pub(super) const CAPTURE_TOOLBAR_DRAG_THRESHOLD_PX: f32 = 4.0;

pub(super) fn find_capture_toolbar_item(id: &str) -> Option<&'static CaptureToolbarItemSpec> {
    CAPTURE_TOOLBAR_ITEMS.iter().find(|it| it.id == id)
}

pub(super) fn default_capture_toolbar_order() -> Vec<String> {
    CAPTURE_TOOLBAR_ITEMS.iter().map(|it| it.id.to_string()).collect()
}

/// 归一化工具栏顺序：去除重复与未知 ID，保留用户顺序并自动按默认顺序补齐新增项（长度恒等于 20）
pub(super) fn normalize_capture_toolbar_order(raw: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(CAPTURE_TOOLBAR_ITEMS.len());
    let mut seen = HashSet::with_capacity(CAPTURE_TOOLBAR_ITEMS.len());
    for item in raw {
        let trimmed = item.trim();
        if find_capture_toolbar_item(trimmed).is_some() && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    for spec in CAPTURE_TOOLBAR_ITEMS {
        if seen.insert(spec.id.to_string()) {
            out.push(spec.id.to_string());
        }
    }
    out
}

/// 归一化隐藏工具列表：去重、过滤未知 ID，保持确定性顺序
pub(super) fn normalize_capture_toolbar_hidden(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in raw {
        let trimmed = item.trim();
        if find_capture_toolbar_item(trimmed).is_some() && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// 从 `self.domains["capture"]` 安全读取并归一化 `(toolbarOrder, toolbarHidden)`
pub(super) fn extract_capture_toolbar_config(cap_dom: Option<&Value>) -> (Vec<String>, Vec<String>) {
    let raw_order: Vec<String> = cap_dom
        .and_then(|v| v.get("toolbarOrder"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let raw_hidden: Vec<String> = cap_dom
        .and_then(|v| v.get("toolbarHidden"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    (
        normalize_capture_toolbar_order(&raw_order),
        normalize_capture_toolbar_hidden(&raw_hidden),
    )
}

/// 精确匹配当前顺序 + 隐藏集是否命中 3 套一键预设
pub(super) fn active_capture_toolbar_preset(
    order: &[String],
    hidden: &[String],
) -> Option<&'static str> {
    let norm_order = normalize_capture_toolbar_order(order);
    let default_order = default_capture_toolbar_order();
    if norm_order != default_order {
        return None;
    }
    let cur_hidden: HashSet<&str> = hidden.iter().map(String::as_str).collect();
    CAPTURE_TOOLBAR_PRESETS.iter().find_map(|preset| {
        let target: HashSet<&str> = preset.hidden.iter().copied().collect();
        if cur_hidden == target {
            Some(preset.id)
        } else {
            None
        }
    })
}

/// 截图工具栏 20 项原生指针拖拽排序状态机（4px 死区、插入光学亮线、悬浮跟随行，彻底零 `.occlude()` 失焦卡死）
#[derive(Debug, Clone)]
pub(in crate::views::settings_view) struct CaptureToolbarDrag {
    pub item_id: String,
    pub src_idx: usize,
    pub start_y: f32,
    pub cur_x: f32,
    pub cur_y: f32,
    pub active: bool,
    pub drop_idx: usize,
}

impl CaptureToolbarDrag {
    pub(super) fn start(item_id: String, src_idx: usize, start_x: f32, start_y: f32) -> Self {
        Self {
            item_id,
            src_idx,
            start_y,
            cur_x: start_x,
            cur_y: start_y,
            active: false,
            drop_idx: src_idx,
        }
    }

    pub(super) fn update_pointer(&mut self, cur_x: f32, cur_y: f32, list_len: usize) -> bool {
        let prev_active = self.active;
        let prev_drop = self.drop_idx;
        let moved = (cur_x - self.cur_x).abs() >= 0.01 || (cur_y - self.cur_y).abs() >= 0.01;
        self.cur_x = cur_x;
        self.cur_y = cur_y;
        if !self.active && (cur_y - self.start_y).abs() >= CAPTURE_TOOLBAR_DRAG_THRESHOLD_PX {
            self.active = true;
        }
        if self.active {
            self.drop_idx =
                compute_capture_toolbar_drop_index(self.src_idx, list_len, self.start_y, cur_y);
        }
        self.active != prev_active || self.drop_idx != prev_drop || (self.active && moved)
    }

    pub(super) fn finish(self, order: &[String]) -> Option<Vec<String>> {
        if !self.active {
            return None;
        }
        reorder_capture_toolbar_slice(order, self.src_idx, self.drop_idx)
    }
}

/// 纯函数：根据起始行索引与指针相对位移计算精确插入槽位 (`0..=len`)，与滚动容器偏移完全解耦零漂移
pub(super) fn compute_capture_toolbar_drop_index(
    src_idx: usize,
    len: usize,
    start_y: f32,
    cur_y: f32,
) -> usize {
    if len == 0 {
        return 0;
    }
    let rel_y = (src_idx as f32 + 0.5) * CAPTURE_TOOLBAR_ROW_H + (cur_y - start_y);
    let slot = (rel_y / CAPTURE_TOOLBAR_ROW_H).round() as isize;
    slot.clamp(0, len as isize) as usize
}

/// 纯函数：将 `src_idx` 移动到插入槽位 `drop_idx` (`0..=len`)；未实质改变顺序返回 `None`
pub(super) fn reorder_capture_toolbar_slice(
    order: &[String],
    src_idx: usize,
    drop_idx: usize,
) -> Option<Vec<String>> {
    let len = order.len();
    if src_idx >= len || drop_idx > len || drop_idx == src_idx || drop_idx == src_idx + 1 {
        return None;
    }
    let mut next = order.to_vec();
    let item = next.remove(src_idx);
    let insert_at = if drop_idx > src_idx {
        drop_idx - 1
    } else {
        drop_idx
    };
    next.insert(insert_at, item);
    Some(next)
}


impl SettingsAppView {
    // ── 截图工具栏可视化所见即所得定制工作台（排序 / 显隐 / 3 预设 / 实时微预览）──

    fn apply_capture_toolbar_config(
        &mut self,
        next_order: Vec<String>,
        next_hidden: Vec<String>,
        toast: String,
        cx: &mut Context<Self>,
    ) {
        let norm_order = normalize_capture_toolbar_order(&next_order);
        let norm_hidden = normalize_capture_toolbar_hidden(&next_hidden);
        let payload = json!({
            "toolbarOrder": norm_order,
            "toolbarHidden": norm_hidden,
        });
        let dom = self
            .domains
            .entry("capture".to_string())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, "toolbarOrder", json!(norm_order));
        write_dotted_value(dom, "toolbarHidden", json!(norm_hidden));
        self.invoke_host_action_and_refresh("capture.updateSettings", payload, toast, "capture", cx);
    }

    fn apply_capture_toolbar_preset(&mut self, preset_id: &str, cx: &mut Context<Self>) {
        let Some(preset) = CAPTURE_TOOLBAR_PRESETS.iter().find(|p| p.id == preset_id) else {
            return;
        };
        let next_order = default_capture_toolbar_order();
        let next_hidden: Vec<String> = preset.hidden.iter().map(|s| (*s).to_string()).collect();
        let pname = preset.localized_label();
        let toast = i18n::tf_str(
            "capture.toolbarCustomizer.toastPresetApplied",
            &[("preset", pname.as_str())],
        );
        self.apply_capture_toolbar_config(next_order, next_hidden, toast, cx);
    }

    fn reset_capture_toolbar_defaults(&mut self, cx: &mut Context<Self>) {
        let toast = i18n::t_or_str(
            "capture.toolbarCustomizer.toastReset",
            "已将截图工具栏恢复为默认顺序与全量显示",
            "Reset capture toolbar to default order and visibility",
        );
        self.apply_capture_toolbar_config(default_capture_toolbar_order(), Vec::new(), toast, cx);
    }

    fn toggle_capture_toolbar_item_visible(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let Some(spec) = find_capture_toolbar_item(item_id) else {
            return;
        };
        let (order, mut hidden) = extract_capture_toolbar_config(self.domains.get("capture"));
        let was_hidden = hidden.iter().any(|x| x == item_id);
        if was_hidden {
            hidden.retain(|x| x != item_id);
        } else {
            hidden.push(item_id.to_string());
        }
        let label = spec.localized_label();
        let toast = if was_hidden {
            i18n::tf_str(
                "capture.toolbarCustomizer.toastShown",
                &[("label", label.as_str())],
            )
        } else {
            i18n::tf_str(
                "capture.toolbarCustomizer.toastHidden",
                &[("label", label.as_str())],
            )
        };
        self.apply_capture_toolbar_config(order, hidden, toast, cx);
    }

    fn move_capture_toolbar_item(&mut self, item_id: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(spec) = find_capture_toolbar_item(item_id) else {
            return;
        };
        let (mut order, hidden) = extract_capture_toolbar_config(self.domains.get("capture"));
        let Some(idx) = order.iter().position(|x| x == item_id) else {
            return;
        };
        let target = (idx as isize + delta).clamp(0, (order.len().saturating_sub(1)) as isize) as usize;
        if target == idx {
            return;
        }
        let item = order.remove(idx);
        order.insert(target, item);
        let label = spec.localized_label();
        let rank_s = (target + 1).to_string();
        let toast = i18n::tf_str(
            "capture.toolbarCustomizer.toastReordered",
            &[("label", label.as_str()), ("rank", rank_s.as_str())],
        );
        self.apply_capture_toolbar_config(order, hidden, toast, cx);
    }

    fn begin_capture_toolbar_drag(
        &mut self,
        item_id: String,
        src_idx: usize,
        cur_x: f32,
        cur_y: f32,
        cx: &mut Context<Self>,
    ) {
        self.capture_toolbar_drag = Some(CaptureToolbarDrag::start(item_id, src_idx, cur_x, cur_y));
        cx.notify();
    }

    pub(in crate::views::settings_view) fn handle_capture_toolbar_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.capture_toolbar_drag.is_none() {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_capture_toolbar_drag(cx);
            return;
        }
        let Some(mut drag) = self.capture_toolbar_drag.clone() else {
            return;
        };
        let cur_x = f32::from(ev.position.x);
        let cur_y = f32::from(ev.position.y);
        let (order, _) = extract_capture_toolbar_config(self.domains.get("capture"));
        let changed = drag.update_pointer(cur_x, cur_y, order.len());
        self.capture_toolbar_drag = Some(drag);
        if changed {
            cx.notify();
        }
    }

    pub(in crate::views::settings_view) fn finish_capture_toolbar_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.capture_toolbar_drag.take() else {
            return;
        };
        let item_id = drag.item_id.clone();
        let (order, hidden) = extract_capture_toolbar_config(self.domains.get("capture"));
        if let Some(next_order) = drag.finish(&order) {
            let final_rank = next_order
                .iter()
                .position(|x| x == &item_id)
                .map(|i| i + 1)
                .unwrap_or(1);
            let label = find_capture_toolbar_item(&item_id)
                .map(|s| s.localized_label())
                .unwrap_or(item_id);
            let rank_s = final_rank.to_string();
            let toast = i18n::tf_str(
                "capture.toolbarCustomizer.toastReordered",
                &[("label", label.as_str()), ("rank", rank_s.as_str())],
            );
            self.apply_capture_toolbar_config(next_order, hidden, toast, cx);
        } else {
            cx.notify();
        }
    }

    pub(in crate::views::settings_view) fn cancel_capture_toolbar_drag(&mut self, cx: &mut Context<Self>) {
        if self.capture_toolbar_drag.take().is_some() {
            cx.notify();
        }
    }

    /// 渲染截图工具栏拖拽排序时的全窗透明指针接管层与微晶跟随幽灵预览行
    pub(in crate::views::settings_view) fn render_capture_toolbar_drag_scrim(
        &self,
        window: &Window,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(drag) = self.capture_toolbar_drag.as_ref() else {
            return div().into_any_element();
        };
        let is_active = drag.active;
        let ghost = is_active.then(|| {
            let spec = find_capture_toolbar_item(&drag.item_id).unwrap_or(&CAPTURE_TOOLBAR_ITEMS[0]);
            let vp = window.viewport_size();
            let vp_w = f32::from(vp.width).max(360.0);
            let vp_h = f32::from(vp.height).max(240.0);
            let ghost_w = 292.0_f32;
            let ghost_h = 36.0_f32;
            let gx = (drag.cur_x - 42.0).clamp(8.0, (vp_w - ghost_w - 8.0).max(8.0));
            let gy = (drag.cur_y - ghost_h * 0.5).clamp(8.0, (vp_h - ghost_h - 8.0).max(8.0));
            let display_rank = if drag.drop_idx > drag.src_idx {
                drag.drop_idx
            } else {
                drag.drop_idx + 1
            };

            h_dir()
                .absolute()
                .left(px(gx))
                .top(px(gy))
                .w(px(ghost_w))
                .h(px(ghost_h))
                .px(px(10.0))
                .gap(px(8.0))
                .rounded(px(R_CONTROL + 2.0))
                .items_center()
                .bg(pal.overlay_bg)
                .border_1()
                .border_color(pal.accent_border)
                .shadow(floating_shadows(pal.dark))
                .child(lucide_svg("grip-vertical", 13.0).text_color(pal.accent_text))
                .child(
                    div()
                        .size(px(20.0))
                        .flex_shrink_0()
                        .rounded(px(99.0))
                        .bg(pal.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(cached_mono_font_family())
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui_kit::white())
                        .child(ltr_isolate(&format!("{display_rank}"))),
                )
                .child(lucide_svg(spec.icon, 14.0).text_color(pal.accent_text))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(spec.localized_label()),
                )
                .child(micro_tag(spec.group.localized_label().to_string(), false, pal))
        });

        div()
            .id("cap-tb-drag-scrim")
            .absolute()
            .inset_0()
            .when(is_active, |d| d.cursor_grabbing())
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_capture_toolbar_drag_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_capture_toolbar_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_capture_toolbar_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.cancel_capture_toolbar_drag(cx);
                }),
            )
            .when_some(ghost, |root, card| root.child(card))
            .into_any_element()
    }

    /// 截图工具栏「可视化所见即所得定制工作台」卡片（实时仿真悬浮微预览 + 3 预设 + 原生指针拖拽排序与显隐开关）
    pub(super) fn render_capture_toolbar_customizer(
        &mut self,
        pal: GpuiPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (order, hidden) = extract_capture_toolbar_config(self.domains.get("capture"));
        let hidden_set: HashSet<&str> = hidden.iter().map(String::as_str).collect();
        let total_count = order.len();
        let visible_specs: Vec<&'static CaptureToolbarItemSpec> = order
            .iter()
            .filter(|id| !hidden_set.contains(id.as_str()))
            .filter_map(|id| find_capture_toolbar_item(id))
            .collect();
        let visible_count = visible_specs.len();
        let active_preset = active_capture_toolbar_preset(&order, &hidden);
        let is_default = active_preset == Some("full");
        let expanded = self.capture_toolbar_customizer_open;

        let vis_s = visible_count.to_string();
        let tot_s = total_count.to_string();
        let visible_badge_txt = i18n::tf_str(
            "capture.toolbarCustomizer.visibleSummary",
            &[("visible", vis_s.as_str()), ("total", tot_s.as_str())],
        );
        let toggle_btn_label = if expanded {
            i18n::t_or_str(
                "capture.toolbarCustomizer.collapseBtn",
                "收起自定义列表",
                "Collapse Customizer",
            )
        } else {
            i18n::tf_str(
                "capture.toolbarCustomizer.expandBtn",
                &[("visible", vis_s.as_str()), ("total", tot_s.as_str())],
            )
        };

        let preview_capsule_bg = if pal.dark {
            crate::theme_bridge::calibrated_rgb(0x1E222E)
        } else {
            crate::theme_bridge::calibrated_rgb(0xFFFFFF)
        };
        let preview_capsule_border = if pal.dark {
            hsla(220.0 / 360.0, 0.24, 0.86, 0.20)
        } else {
            hex_alpha(0x18181B, 0x20)
        };
        let cancel_tip: SharedString = i18n::t_or(
            "capture.toolbarCustomizer.cancelBtnTip",
            "取消截图（固定）",
            "Cancel Capture (Pinned)",
        );
        let done_tip: SharedString = i18n::t_or(
            "capture.toolbarCustomizer.doneBtnTip",
            "完成截图（固定）",
            "Finish Capture (Pinned)",
        );

        // 构造顶部实时仿真悬浮工具栏胶囊内的可见图标与智能分组竖线
        let mut preview_children: Vec<AnyElement> = Vec::with_capacity(visible_specs.len() * 2 + 4);
        let mut prev_group: Option<CaptureToolbarGroup> = None;
        for (pi, spec) in visible_specs.iter().enumerate() {
            if let Some(pg) = prev_group {
                if pg != spec.group {
                    preview_children.push(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .mx(px(3.0))
                            .flex_shrink_0()
                            .bg(pal.divider)
                            .into_any_element(),
                    );
                }
            }
            prev_group = Some(spec.group);
            let tip_lbl: SharedString = spec.localized_label().into();
            let icon_col = if spec.id == "inpaint" {
                pal.accent_text
            } else {
                pal.text_primary
            };
            preview_children.push(
                div()
                    .id(SharedString::from(format!("cap-tb-prev-{pi}-{}", spec.id)))
                    .size(px(28.0))
                    .flex_shrink_0()
                    .rounded(px(7.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(pal.wash_strong))
                    .tooltip(move |w, cx| Tooltip::new(tip_lbl.clone()).build(w, cx))
                    .child(lucide_svg(spec.icon, 14.0).text_color(icon_col))
                    .into_any_element(),
            );
        }
        if !visible_specs.is_empty() {
            preview_children.push(
                div()
                    .w(px(1.0))
                    .h(px(14.0))
                    .mx(px(3.0))
                    .flex_shrink_0()
                    .bg(pal.divider)
                    .into_any_element(),
            );
        }
        // 锁定最右侧固定项：取消 (×) 与 绿色完成 (✓)
        preview_children.push(
            div()
                .id("cap-tb-prev-locked-cancel")
                .size(px(28.0))
                .flex_shrink_0()
                .rounded(px(7.0))
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(hex_alpha(0xEF4444, if pal.dark { 0x2A } else { 0x18 })))
                .tooltip(move |w, cx| Tooltip::new(cancel_tip.clone()).build(w, cx))
                .child(lucide_svg("x", 14.0).text_color(pal.text_secondary))
                .into_any_element(),
        );
        preview_children.push(
            div()
                .id("cap-tb-prev-locked-done")
                .size(px(28.0))
                .flex_shrink_0()
                .rounded(px(7.0))
                .bg(pal.success)
                .shadow(pill_shadows(pal.dark))
                .flex()
                .items_center()
                .justify_center()
                .tooltip(move |w, cx| Tooltip::new(done_tip.clone()).build(w, cx))
                .child(lucide_svg("check", 14.5).text_color(gpui_kit::white()))
                .into_any_element(),
        );

        let active_drag = self.capture_toolbar_drag.as_ref().filter(|d| d.active);
        let drag_src_idx = active_drag.map(|d| d.src_idx);
        let drag_drop_idx = active_drag.map(|d| d.drop_idx);

        let render_drop_line = || {
            h_dir()
                .w_full()
                .h(px(2.0))
                .items_center()
                .bg(pal.accent)
                .child(
                    div()
                        .size(px(6.0))
                        .rounded(px(99.0))
                        .bg(pal.accent)
                        .flex_shrink_0(),
                )
        };

        elevated_card(pal)
            .p(px(14.0))
            .gap(px(11.0))
            // 1. 头部：标题 + 数量徽章 + 3 套一键场景预设 + 恢复默认
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.0))
                            .items_center()
                            .child(lucide_svg("sliders-horizontal", 15.0).text_color(pal.accent_text))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(7.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "capture.toolbarCustomizer.title",
                                                        "截图工具栏自定义（排序与显隐）",
                                                        "Capture Toolbar Customizer (Order & Visibility)",
                                                    )),
                                            )
                                            .child(micro_tag(visible_badge_txt, !is_default, pal)),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "capture.toolbarCustomizer.subtitle",
                                                "拖拽调整标注与能力按钮顺序，隐藏不常用项，实时预览悬浮工具栏效果",
                                                "Drag to reorder tools, hide rarely used buttons, and preview the floating toolbar live",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                segmented_track(pal)
                                    .flex_wrap()
                                    .children(CAPTURE_TOOLBAR_PRESETS.iter().map(|preset| {
                                        let pid = preset.id;
                                        segmented_item(
                                            SharedString::from(format!("cap-tb-preset-{pid}")),
                                            preset.localized_label(),
                                            active_preset == Some(pid),
                                            24.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.apply_capture_toolbar_preset(pid, cx);
                                        }))
                                    })),
                            )
                            .child(
                                std_button(
                                    "cap-tb-reset-default",
                                    i18n::t_or(
                                        "capture.toolbarCustomizer.resetDefault",
                                        "恢复默认",
                                        "Reset Default",
                                    ),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .disabled(is_default)
                                .icon(t3k_btn_icon("rotate-ccw"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reset_capture_toolbar_defaults(cx);
                                })),
                            ),
                    ),
            )
            // 2. 顶部实时仿真悬浮工具栏微预览舞台（所见即所得）
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .p(px(12.0))
                    .gap(px(9.0))
                    .rounded(px(R_CONTROL + 2.0))
                    .bg(pal.control_track)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(status_pill(
                                pal.success,
                                i18n::t_or_str(
                                    "capture.toolbarCustomizer.livePreviewBadge",
                                    "实时仿真预览",
                                    "Live Preview",
                                ),
                                pal,
                            ))
                            .child(
                                std_button(
                                    "cap-tb-toggle-expand",
                                    toggle_btn_label,
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon(if expanded {
                                    "chevron-up"
                                } else {
                                    "chevron-down"
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.capture_toolbar_customizer_open =
                                        !this.capture_toolbar_customizer_open;
                                    this.capture_toolbar_drag = None;
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .py(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                h_flex()
                                    .max_w_full()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_center()
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .gap(px(2.5))
                                    .rounded(px(10.0))
                                    .bg(preview_capsule_bg)
                                    .border_1()
                                    .border_color(preview_capsule_border)
                                    .shadow(floating_shadows(pal.dark))
                                    .children(preview_children),
                            ),
                    ),
            )
            // 3. 展开态：20 行单列原生指针拖拽排序 + 显隐开关列表
            .when(expanded, |card| {
                let tip_up: SharedString = i18n::t_or(
                    "capture.toolbarCustomizer.moveUp",
                    "上移一项",
                    "Move Up",
                );
                let tip_dn: SharedString = i18n::t_or(
                    "capture.toolbarCustomizer.moveDown",
                    "下移一项",
                    "Move Down",
                );
                card.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(px(7.0))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::t_or(
                                    "capture.toolbarCustomizer.dragHint",
                                    "按住任意行拖拽调整顺序，或使用右侧开关控制显隐（右键取消拖拽）",
                                    "Drag any row to reorder, or toggle switches on the right (right-click cancels drag)",
                                )),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .overflow_hidden()
                                .children(order.iter().enumerate().map(|(idx, item_id)| {
                                    let spec = find_capture_toolbar_item(item_id)
                                        .unwrap_or(&CAPTURE_TOOLBAR_ITEMS[0]);
                                    let enabled = !hidden_set.contains(item_id.as_str());
                                    let is_first = idx == 0;
                                    let is_last = idx + 1 >= total_count;
                                    let is_dragging_self = drag_src_idx == Some(idx);
                                    let show_drop_before = drag_drop_idx == Some(idx)
                                        && drag_src_idx.is_some_and(|s| idx != s && idx != s + 1);
                                    let show_drop_after_last = is_last
                                        && drag_drop_idx == Some(total_count)
                                        && drag_src_idx.is_some_and(|s| s + 1 != total_count);

                                    let id_drag = item_id.clone();
                                    let id_up = item_id.clone();
                                    let id_dn = item_id.clone();
                                    let id_sw = item_id.clone();
                                    let row_group: SharedString =
                                        format!("cap-tb-grp-{item_id}").into();
                                    let tip_u = tip_up.clone();
                                    let tip_d = tip_dn.clone();

                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .when(show_drop_before, |col| col.child(render_drop_line()))
                                        .child(
                                            h_dir()
                                                .id(SharedString::from(format!(
                                                    "cap-tb-row-{item_id}"
                                                )))
                                                .group(row_group.clone())
                                                .w_full()
                                                .min_w_0()
                                                .h(px(CAPTURE_TOOLBAR_ROW_H))
                                                .px(px(10.0))
                                                .gap(px(8.0))
                                                .items_center()
                                                .justify_between()
                                                .cursor_grab()
                                                .when(idx > 0 && !show_drop_before, |r| {
                                                    r.border_t_1().border_color(pal.border_hairline)
                                                })
                                                .when(!enabled && !is_dragging_self, |r| {
                                                    r.opacity(0.56)
                                                })
                                                .when(is_dragging_self, |r| {
                                                    r.opacity(0.32).bg(pal.control_track)
                                                })
                                                .when(active_drag.is_none(), |r| {
                                                    r.hover(|s| s.bg(pal.wash))
                                                })
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(
                                                        move |this, ev: &MouseDownEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            this.begin_capture_toolbar_drag(
                                                                id_drag.clone(),
                                                                idx,
                                                                f32::from(ev.position.x),
                                                                f32::from(ev.position.y),
                                                                cx,
                                                            );
                                                        },
                                                    ),
                                                )
                                                // 左侧：6 点抓手 + 序号 + 图标 + 工具名 + 分组微标
                                                .child(
                                                    h_dir()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("grip-vertical", 13.0)
                                                                .flex_shrink_0()
                                                                .text_color(pal.text_muted),
                                                        )
                                                        .child(
                                                            div()
                                                                .size(px(20.0))
                                                                .flex_shrink_0()
                                                                .rounded(px(99.0))
                                                                .bg(if enabled {
                                                                    pal.control_track
                                                                } else {
                                                                    pal.wash
                                                                })
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .font_family(
                                                                    cached_mono_font_family(),
                                                                )
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_CAPTION,
                                                                ))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .tabular_nums()
                                                                .text_color(pal.text_secondary)
                                                                .child(ltr_isolate(&format!(
                                                                    "{}",
                                                                    idx + 1
                                                                ))),
                                                        )
                                                        .child(
                                                            lucide_svg(spec.icon, 14.5)
                                                                .flex_shrink_0()
                                                                .text_color(if enabled {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_muted
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_BODY,
                                                                ))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .child(spec.localized_label()),
                                                        )
                                                        .child(micro_tag(
                                                            spec.group.localized_label().to_string(),
                                                            false,
                                                            pal,
                                                        )),
                                                )
                                                // 右侧：悬停显隐上下微调箭头 + 显隐开关 Switch
                                                .child(
                                                    h_dir()
                                                        .flex_shrink_0()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| {
                                                                cx.stop_propagation();
                                                            },
                                                        )
                                                        .child(
                                                            h_dir()
                                                                .gap(px(2.0))
                                                                .items_center()
                                                                .invisible()
                                                                .when(active_drag.is_none(), |el| {
                                                                    el.group_hover(
                                                                        row_group.clone(),
                                                                        |s| s.visible(),
                                                                    )
                                                                })
                                                                .child(
                                                                    div()
                                                                        .id(SharedString::from(
                                                                            format!(
                                                                                "cap-tb-up-{item_id}"
                                                                            ),
                                                                        ))
                                                                        .size(px(22.0))
                                                                        .rounded(px(5.0))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .when(!is_first, |el| {
                                                                            el.cursor_pointer()
                                                                                .hover(|s| {
                                                                                    s.bg(
                                                                                        pal.wash_strong,
                                                                                    )
                                                                                })
                                                                                .tooltip(
                                                                                    move |w, cx| {
                                                                                        Tooltip::new(
                                                                                            tip_u
                                                                                                .clone(
                                                                                                ),
                                                                                        )
                                                                                        .build(
                                                                                            w, cx,
                                                                                        )
                                                                                    },
                                                                                )
                                                                                .on_click(
                                                                                    cx.listener(
                                                                                        move |this,
                                                                                              _,
                                                                                              _,
                                                                                              cx| {
                                                                                            this.move_capture_toolbar_item(&id_up, -1, cx);
                                                                                        },
                                                                                    ),
                                                                                )
                                                                        })
                                                                        .when(is_first, |el| {
                                                                            el.opacity(0.28)
                                                                        })
                                                                        .child(
                                                                            lucide_svg(
                                                                                "chevron-up",
                                                                                13.0,
                                                                            )
                                                                            .text_color(
                                                                                pal.text_secondary,
                                                                            ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id(SharedString::from(
                                                                            format!(
                                                                                "cap-tb-dn-{item_id}"
                                                                            ),
                                                                        ))
                                                                        .size(px(22.0))
                                                                        .rounded(px(5.0))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .when(!is_last, |el| {
                                                                            el.cursor_pointer()
                                                                                .hover(|s| {
                                                                                    s.bg(
                                                                                        pal.wash_strong,
                                                                                    )
                                                                                })
                                                                                .tooltip(
                                                                                    move |w, cx| {
                                                                                        Tooltip::new(
                                                                                            tip_d
                                                                                                .clone(
                                                                                                ),
                                                                                        )
                                                                                        .build(
                                                                                            w, cx,
                                                                                        )
                                                                                    },
                                                                                )
                                                                                .on_click(
                                                                                    cx.listener(
                                                                                        move |this,
                                                                                              _,
                                                                                              _,
                                                                                              cx| {
                                                                                            this.move_capture_toolbar_item(&id_dn, 1, cx);
                                                                                        },
                                                                                    ),
                                                                                )
                                                                        })
                                                                        .when(is_last, |el| {
                                                                            el.opacity(0.28)
                                                                        })
                                                                        .child(
                                                                            lucide_svg(
                                                                                "chevron-down",
                                                                                13.0,
                                                                            )
                                                                            .text_color(
                                                                                pal.text_secondary,
                                                                            ),
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            Switch::new(SharedString::from(
                                                                format!("cap-tb-sw-{item_id}"),
                                                            ))
                                                            .checked(enabled)
                                                            .on_click(cx.listener(
                                                                move |this, _checked, _, cx| {
                                                                    this.toggle_capture_toolbar_item_visible(
                                                                        &id_sw, cx,
                                                                    );
                                                                },
                                                            )),
                                                        ),
                                                ),
                                        )
                                        .when(show_drop_after_last, |col| {
                                            col.child(render_drop_line())
                                        })
                                })),
                        ),
                )
            })
            // 4. 底部锁定防误锁提示行
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.5))
                    .child(lucide_svg("lock", 12.5).flex_shrink_0().text_color(pal.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or(
                                "capture.toolbarCustomizer.lockedNote",
                                "取消与完成按钮固定显示在工具栏最右侧，防止误隐藏导致无法结束截图",
                                "Cancel and Done buttons stay pinned on the far right so you can never lock yourself out",
                            )),
                    ),
            )
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_mouse_shortcuts_capture_middle_and_side_buttons_and_reject_other_targets() {
        let bare = gpui_kit::Modifiers::default();
        assert_eq!(
            format_inline_mouse_button_shortcut("setting:cap-sc-pin", gpui_kit::MouseButton::Middle, bare)
                .as_deref(),
            Some("MouseMiddle")
        );
        assert_eq!(
            format_inline_mouse_button_shortcut(
                "setting:cap-sc-pin",
                gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back),
                bare
            )
            .as_deref(),
            Some("MouseX1")
        );
        assert_eq!(
            format_inline_mouse_button_shortcut(
                "setting:cap-sc-translate",
                gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Forward),
                bare
            )
            .as_deref(),
            Some("MouseX2")
        );
        let ctrl_shift = gpui_kit::Modifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            format_inline_mouse_button_shortcut(
                "setting:cap-sc-ocr",
                gpui_kit::MouseButton::Middle,
                ctrl_shift
            )
            .as_deref(),
            Some("Ctrl+Shift+MouseMiddle")
        );
        assert_eq!(
            format_inline_mouse_button_shortcut("setting:srch-preview-sc", gpui_kit::MouseButton::Middle, bare),
            None
        );
        assert_eq!(
            format_inline_mouse_button_shortcut("workflow:wf_1", gpui_kit::MouseButton::Middle, bare),
            None
        );
        assert!(is_safe_solo_global_key_token("PrintScreen"));
        assert!(is_safe_solo_global_key_token("Pause"));
        assert!(is_safe_solo_global_key_token("Num+"));
        assert!(is_safe_solo_global_key_token("MediaPlayPause"));
        assert!(!is_safe_solo_global_key_token("A"));
        assert!(capture_action_builtin_override_hint("T").is_some());
        assert!(capture_action_builtin_override_hint("MouseMiddle").is_none());
    }
}
