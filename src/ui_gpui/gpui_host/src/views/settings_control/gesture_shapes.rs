// ─────────────────────────────────────────────────────────────────────────────
// settings_control/gesture_shapes.rs — 32 点几何/自由形状轨迹库、手绘录制画板与
// 应用规则 Aitiy 分层继承/覆写可视化组件
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    canvas, point, Bounds, Hsla, LineCap, LineJoin, PathBuilder, PathStyle, Pixels, StrokeOptions,
};

use super::*;

// ═════════════════════════════════════════════════════════════════════════════
// 1. 自由形状轨迹库状态模型与自有轻量异步回包队列（零耦合 async_queue.rs）
// ═════════════════════════════════════════════════════════════════════════════

static GESTURE_SHAPES_ASYNC_QUEUE: OnceLock<Mutex<Vec<(String, Value)>>> = OnceLock::new();

fn push_shapes_async(tag: impl Into<String>, val: Value, dirty: &super::super::AsyncWakeFlag) {
    let q = GESTURE_SHAPES_ASYNC_QUEUE.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut guard) = q.lock() {
        guard.push((tag.into(), val));
    }
    dirty.store(true, Ordering::Release);
}

/// 单个几何或自定义手绘形状目录项（32 点 [0..1] 归一化坐标）
#[derive(Debug, Clone)]
pub struct GestureShapeItem {
    pub id: String,
    pub code: String,
    pub name: String,
    #[allow(dead_code)]
    pub builtin: bool,
    #[allow(dead_code)]
    pub is_closed_loop: bool,
    pub points: Vec<(f32, f32)>,
}

/// 挂载在 `SettingsAppView` 上的独立自由形状轨迹库与手绘画板状态
#[derive(Debug, Clone)]
pub struct GestureShapesState {
    pub loaded: bool,
    pub loading: bool,
    pub builtin_shapes: Vec<GestureShapeItem>,
    pub custom_shapes: Vec<GestureShapeItem>,
    pub library_open: bool,
    pub recorder_open: bool,
    pub drawing: bool,
    pub draw_points: Vec<(f32, f32)>,
    pub normalized_preview: Vec<(f32, f32)>,
    pub canvas_origin: Rc<Cell<(f32, f32)>>,
}

impl Default for GestureShapesState {
    fn default() -> Self {
        Self {
            loaded: false,
            loading: false,
            builtin_shapes: default_builtin_gesture_shapes(),
            custom_shapes: Vec::new(),
            library_open: false,
            recorder_open: false,
            drawing: false,
            draw_points: Vec::new(),
            normalized_preview: Vec::new(),
            canvas_origin: Rc::new(Cell::new((0.0, 0.0))),
        }
    }
}

/// 等弧长重采样并等比归一化为 32 点 `[0.08..0.92]` 坐标（与 C++ `normalizeRawPointsTo32` 100% 同构）
pub(super) fn resample_and_normalize_shape_32(raw: &[(f32, f32)]) -> Vec<(f32, f32)> {
    const N: usize = 32;
    if raw.len() < 2 {
        return Vec::new();
    }
    let mut total_len = 0.0f32;
    for pair in raw.windows(2) {
        total_len += (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1);
    }
    if !total_len.is_finite() || total_len < 1e-3 {
        return Vec::new();
    }

    let step = total_len / (N - 1) as f32;
    let mut out: Vec<(f32, f32)> = Vec::with_capacity(N);
    out.push(raw[0]);
    let mut accum = 0.0f32;
    let mut prev = raw[0];

    for &curr in &raw[1..] {
        if out.len() >= N {
            break;
        }
        let mut seg_len = (curr.0 - prev.0).hypot(curr.1 - prev.1);
        while seg_len > 1e-5 && accum + seg_len >= step && out.len() < N {
            let t = (step - accum) / seg_len;
            let interp = (prev.0 + (curr.0 - prev.0) * t, prev.1 + (curr.1 - prev.1) * t);
            out.push(interp);
            prev = interp;
            seg_len = (curr.0 - prev.0).hypot(curr.1 - prev.1);
            accum = 0.0;
        }
        accum += seg_len;
        prev = curr;
    }
    while out.len() < N {
        out.push(*raw.last().unwrap());
    }

    let (mut min_x, mut max_x) = (out[0].0, out[0].0);
    let (mut min_y, mut max_y) = (out[0].1, out[0].1);
    for &(x, y) in &out {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let w = max_x - min_x;
    let h = max_y - min_y;
    let span = w.max(h);
    if span < 1e-4 {
        return Vec::new();
    }
    let margin = 0.08f32;
    let inner = 1.0 - 2.0 * margin;
    let scale = inner / span;
    let ox = margin + (inner - w * scale) * 0.5;
    let oy = margin + (inner - h * scale) * 0.5;
    for p in &mut out {
        p.0 = (p.0 - min_x) * scale + ox;
        p.1 = (p.1 - min_y) * scale + oy;
    }
    out
}

/// 离线内置 6 类几何形状 32 点矢量模板（首帧零等待，连上 IPC 后与后端同步）
pub(super) fn default_builtin_gesture_shapes() -> Vec<GestureShapeItem> {
    let circle_raw: Vec<(f32, f32)> = (0..=48)
        .map(|i| {
            let ang = -std::f32::consts::FRAC_PI_2 + 2.0 * std::f32::consts::PI * (i as f32 / 48.0);
            (0.5 + 0.42 * ang.cos(), 0.5 + 0.42 * ang.sin())
        })
        .collect();
    let square_raw = vec![(0.10, 0.10), (0.90, 0.10), (0.90, 0.90), (0.10, 0.90), (0.10, 0.10)];
    let triangle_raw = vec![(0.50, 0.10), (0.90, 0.86), (0.10, 0.86), (0.50, 0.10)];
    let check_raw = vec![(0.12, 0.54), (0.38, 0.84), (0.88, 0.18)];
    let z_raw = vec![(0.12, 0.16), (0.88, 0.16), (0.14, 0.84), (0.88, 0.84)];
    let alpha_raw = vec![
        (0.86, 0.20), (0.72, 0.36), (0.58, 0.56), (0.42, 0.76),
        (0.28, 0.84), (0.16, 0.78), (0.10, 0.62), (0.12, 0.42),
        (0.20, 0.24), (0.34, 0.18), (0.48, 0.26), (0.60, 0.44),
        (0.72, 0.64), (0.86, 0.82),
    ];

    vec![
        GestureShapeItem {
            id: "circle".into(),
            code: "SHAPE:circle".into(),
            name: i18n::tr_zh_str("圆形"),
            builtin: true,
            is_closed_loop: true,
            points: resample_and_normalize_shape_32(&circle_raw),
        },
        GestureShapeItem {
            id: "square".into(),
            code: "SHAPE:square".into(),
            name: i18n::tr_zh_str("方形"),
            builtin: true,
            is_closed_loop: true,
            points: resample_and_normalize_shape_32(&square_raw),
        },
        GestureShapeItem {
            id: "triangle".into(),
            code: "SHAPE:triangle".into(),
            name: i18n::tr_zh_str("三角形"),
            builtin: true,
            is_closed_loop: true,
            points: resample_and_normalize_shape_32(&triangle_raw),
        },
        GestureShapeItem {
            id: "check".into(),
            code: "SHAPE:check".into(),
            name: i18n::tr_zh_str("对勾"),
            builtin: true,
            is_closed_loop: false,
            points: resample_and_normalize_shape_32(&check_raw),
        },
        GestureShapeItem {
            id: "z_shape".into(),
            code: "SHAPE:z_shape".into(),
            name: i18n::tr_zh_str("Z 字形"),
            builtin: true,
            is_closed_loop: false,
            points: resample_and_normalize_shape_32(&z_raw),
        },
        GestureShapeItem {
            id: "alpha".into(),
            code: "SHAPE:alpha".into(),
            name: i18n::tr_zh_str("阿尔法环"),
            builtin: true,
            is_closed_loop: false,
            points: resample_and_normalize_shape_32(&alpha_raw),
        },
    ]
}

fn parse_shape_item_from_json(v: &Value, builtin: bool) -> Option<GestureShapeItem> {
    let id = v.get("id").and_then(Value::as_str)?.trim().to_ascii_lowercase();
    if id.is_empty() {
        return None;
    }
    let code = v
        .get("code")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("SHAPE:{id}"));
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_string();
    let is_closed_loop = v.get("isClosedLoop").and_then(Value::as_bool).unwrap_or(false);
    let points: Vec<(f32, f32)> = v
        .get("points")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|pt| {
                    if let Some(pair) = pt.as_array() {
                        if pair.len() >= 2 {
                            return Some((pair[0].as_f64()? as f32, pair[1].as_f64()? as f32));
                        }
                    } else if pt.is_object() {
                        return Some((
                            pt.get("x")?.as_f64()? as f32,
                            pt.get("y")?.as_f64()? as f32,
                        ));
                    }
                    None
                })
                .collect()
        })
        .unwrap_or_default();
    Some(GestureShapeItem {
        id,
        code,
        name,
        builtin,
        is_closed_loop,
        points,
    })
}

// ═════════════════════════════════════════════════════════════════════════════
// 2. GPUI 高保真 32 点矢量形状预览原语（零 Emoji、抗锯齿圆帽）
// ═════════════════════════════════════════════════════════════════════════════

fn paint_shape_polyline(
    window: &mut Window,
    x0: f32,
    y0: f32,
    pts: &[(f32, f32)],
    width: f32,
    color: Hsla,
) {
    if pts.len() < 2 || color.a <= 0.004 {
        return;
    }
    let mut pb = PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 4.0,
    }));
    for (i, &(px_v, py_v)) in pts.iter().enumerate() {
        let pt = point(px(x0 + px_v), px(y0 + py_v));
        if i == 0 {
            pb.move_to(pt);
        } else {
            pb.line_to(pt);
        }
    }
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn paint_shape_dot(window: &mut Window, cx: f32, cy: f32, r: f32, color: Hsla) {
    if r <= 0.2 || color.a <= 0.004 {
        return;
    }
    let k = r * 0.5522848;
    let mut pb = PathBuilder::fill();
    pb.move_to(point(px(cx), px(cy - r)));
    pb.cubic_bezier_to(
        point(px(cx + r), px(cy)),
        point(px(cx + k), px(cy - r)),
        point(px(cx + r), px(cy - k)),
    );
    pb.cubic_bezier_to(
        point(px(cx), px(cy + r)),
        point(px(cx + r), px(cy + k)),
        point(px(cx + k), px(cy + r)),
    );
    pb.cubic_bezier_to(
        point(px(cx - r), px(cy)),
        point(px(cx - k), px(cy + r)),
        point(px(cx - r), px(cy + k)),
    );
    pb.cubic_bezier_to(
        point(px(cx), px(cy - r)),
        point(px(cx - r), px(cy - k)),
        point(px(cx - k), px(cy - r)),
    );
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// 渲染 32 点归一化自由/几何形状的高保真矢量轨迹预览盒
pub(super) fn render_named_shape_preview(
    _id: SharedString,
    points_norm: Vec<(f32, f32)>,
    width: f32,
    height: f32,
    dimmed: bool,
    highlighted: bool,
    pal: GpuiPalette,
) -> Div {
    let stroke_col = if dimmed {
        pal.text_muted
    } else if highlighted {
        pal.accent
    } else {
        pal.accent_text
    };
    let glow_col = if dimmed {
        hsla(0.0, 0.0, 0.5, 0.10)
    } else {
        hex_alpha(pal.accent_hex, 0x2E)
    };
    let stroke_w = if height >= 80.0 { 2.6 } else if height >= 44.0 { 2.1 } else { 1.8 };

    div()
        .w(px(width))
        .h(px(height))
        .flex_shrink_0()
        .rounded(px(R_CONTROL))
        .bg(if highlighted { pal.accent_soft } else { pal.surface_elevated })
        .border_1()
        .border_color(if highlighted { pal.accent_border } else { pal.border_hairline })
        .overflow_hidden()
        .child(
            canvas(
                |_bounds, _w, _cx| (),
                move |bounds: Bounds<Pixels>, _, window, _cx| {
                    if points_norm.len() < 2 {
                        return;
                    }
                    let x0 = f32::from(bounds.origin.x);
                    let y0 = f32::from(bounds.origin.y);
                    let bw = f32::from(bounds.size.width).max(16.0);
                    let bh = f32::from(bounds.size.height).max(16.0);
                    let pad = (bw.min(bh) * 0.14).clamp(4.0, 12.0);
                    let side = (bw - pad * 2.0).min(bh - pad * 2.0).max(8.0);
                    let ox = (bw - side) * 0.5;
                    let oy = (bh - side) * 0.5;
                    let mapped: Vec<(f32, f32)> = points_norm
                        .iter()
                        .map(|&(nx, ny)| (ox + nx * side, oy + ny * side))
                        .collect();
                    paint_shape_polyline(window, x0, y0, &mapped, stroke_w * 2.1, glow_col);
                    paint_shape_polyline(window, x0, y0, &mapped, stroke_w, stroke_col);
                    if let Some(&(sx, sy)) = mapped.first() {
                        paint_shape_dot(window, x0 + sx, y0 + sy, stroke_w * 1.15, stroke_col);
                    }
                    if let Some(&(ex, ey)) = mapped.last() {
                        paint_shape_dot(window, x0 + ex, y0 + ey, stroke_w * 0.85, pal.text_primary);
                    }
                },
            )
            .size_full(),
        )
}

// ═════════════════════════════════════════════════════════════════════════════
// 3. 目标 ①：应用专属规则 Aitiy 分层继承与覆写数据策略 + 纯矢量状态徽章
// ═════════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AppRuleInheritanceState {
    GlobalOwn,
    AppOverride { overrides_global: bool },
    AppDisabled { blocks_global: bool },
    InheritedFromGlobal,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct InheritanceSummaryCounts {
    pub app_override: usize,
    pub app_disabled: usize,
    pub inherited_global: usize,
}

fn mapping_code_upper(m: &Value) -> String {
    m.get("gestureCode")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase()
}

fn is_mapping_effectively_disabled(m: &Value) -> bool {
    let enabled = m.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let is_none_action = m.pointer("/action/type").and_then(Value::as_i64) == Some(5);
    !enabled || is_none_action
}

/// 判定某条归属于当前 Profile 的规则处于哪种分层状态
pub(super) fn classify_app_mapping_inheritance(
    active_profile_name: &str,
    mapping: &Value,
    global_mappings: &[Value],
) -> AppRuleInheritanceState {
    if active_profile_name == "default" {
        return AppRuleInheritanceState::GlobalOwn;
    }
    let key = mapping_code_upper(mapping);
    let has_global = !key.is_empty()
        && global_mappings
            .iter()
            .any(|gm| mapping_code_upper(gm) == key);
    if is_mapping_effectively_disabled(mapping) {
        AppRuleInheritanceState::AppDisabled {
            blocks_global: has_global,
        }
    } else {
        AppRuleInheritanceState::AppOverride {
            overrides_global: has_global,
        }
    }
}

/// 收集当前应用专属 Profile 从全局默认 (`default`) 无缝继承下来的所有有效规则
pub(super) fn collect_inherited_global_mappings(
    active_profile_name: &str,
    app_mappings: &[Value],
    global_mappings: &[Value],
) -> Vec<Value> {
    if active_profile_name == "default" {
        return Vec::new();
    }
    let app_keys: std::collections::HashSet<String> = app_mappings
        .iter()
        .map(mapping_code_upper)
        .filter(|k| !k.is_empty())
        .collect();
    global_mappings
        .iter()
        .filter(|gm| {
            let enabled = gm.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let k = mapping_code_upper(gm);
            enabled && !k.is_empty() && !app_keys.contains(&k)
        })
        .cloned()
        .collect()
}

/// 统计当前应用专属 Profile 的三态分层数量（本应用覆盖 / 本应用已禁用 / 继承自全局）
pub(super) fn compute_inheritance_summary_counts(
    active_profile_name: &str,
    app_mappings: &[Value],
    global_mappings: &[Value],
) -> InheritanceSummaryCounts {
    if active_profile_name == "default" {
        return InheritanceSummaryCounts::default();
    }
    let mut counts = InheritanceSummaryCounts::default();
    for m in app_mappings {
        match classify_app_mapping_inheritance(active_profile_name, m, global_mappings) {
            AppRuleInheritanceState::AppOverride { .. } => counts.app_override += 1,
            AppRuleInheritanceState::AppDisabled { .. } => counts.app_disabled += 1,
            _ => {}
        }
    }
    counts.inherited_global =
        collect_inherited_global_mappings(active_profile_name, app_mappings, global_mappings).len();
    counts
}

/// 判定分层来源筛选器 ("all" | "override" | "inherited" | "disabled") 是否放行当前行
pub(super) fn inheritance_filter_matches(state: AppRuleInheritanceState, filter: &str) -> bool {
    match filter {
        "override" => matches!(state, AppRuleInheritanceState::AppOverride { .. }),
        "inherited" => matches!(state, AppRuleInheritanceState::InheritedFromGlobal),
        "disabled" => matches!(state, AppRuleInheritanceState::AppDisabled { .. }),
        _ => true,
    }
}

/// 纯矢量 + 微晶胶囊分层状态徽章（严禁 Emoji）：本应用覆盖 / 继承自全局 / 本应用已禁用
pub(super) fn render_inheritance_state_badge(
    state: AppRuleInheritanceState,
    pal: GpuiPalette,
) -> Option<AnyElement> {
    let (icon, label, bg, border, fg) = match state {
        AppRuleInheritanceState::GlobalOwn => return None,
        AppRuleInheritanceState::AppOverride { .. } => (
            "layers",
            i18n::tr_zh_str("本应用覆盖"),
            pal.accent_soft,
            pal.accent_border,
            pal.accent_text,
        ),
        AppRuleInheritanceState::InheritedFromGlobal => (
            "globe",
            i18n::tr_zh_str("继承自全局"),
            pal.surface_elevated,
            pal.border_hairline,
            pal.text_secondary,
        ),
        AppRuleInheritanceState::AppDisabled { .. } => (
            "ban",
            i18n::tr_zh_str("本应用已禁用"),
            pal.control_track,
            pal.border_subtle,
            pal.text_muted,
        ),
    };
    Some(
        h_dir()
            .flex_shrink_0()
            .px(px(6.5))
            .py(px(1.5))
            .rounded(px(99.0))
            .bg(bg)
            .border_1()
            .border_color(border)
            .gap(px(4.0))
            .items_center()
            .child(lucide_svg(icon, 11.0).flex_shrink_0().text_color(fg))
            .child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child(label),
            )
            .into_any_element(),
    )
}

// ═════════════════════════════════════════════════════════════════════════════
// 4. SettingsAppView 扩展方法：形状库异步同步、画板录制与分层继承 UI 渲染
// ═════════════════════════════════════════════════════════════════════════════

/// 规则表预计算视图快照（把分层继承筛选、搜索与统计收敛至 gesture_shapes.rs，保持 gesture_rules.rs 精简）
pub(super) struct GestureRulesTableView {
    pub global_mappings: Vec<Value>,
    pub inherit_filter: String,
    pub inherit_summary: InheritanceSummaryCounts,
    pub filtered_mappings: Vec<(usize, Value)>,
    pub inherited_filtered: Vec<Value>,
}

impl SettingsAppView {
    /// 构建鼠标手势规则表的声明式触发方式 `FacetFilterBar`（自动裁剪 0 条分类并收敛至单枚「筛选」Portal 下拉）
    pub(super) fn build_gesture_category_facet_bar(
        &self,
        mappings: &[Value],
        cat_specs: &[(&'static str, String)],
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> super::super::settings_choice_dropdown::PageFacetBarUi {
        use std::rc::Rc;
        use crate::filter_bar::{FacetBarMode, FacetDimensionSpec, FacetOptionSpec};

        let mut opts = vec![FacetOptionSpec::always(
            "all",
            i18n::tr_zh("全部"),
            Some(mappings.len()),
        )];
        for (cid, lbl) in &cat_specs[1..] {
            let cnt = mappings
                .iter()
                .filter(|m| {
                    let code = m.get("gestureCode").and_then(Value::as_str).unwrap_or("");
                    gesture_mapping_matches_category(code, cid)
                })
                .count();
            opts.push(FacetOptionSpec::when_non_empty(
                *cid,
                SharedString::from(lbl.clone()),
                cnt,
            ));
        }
        self.build_page_facet_bar(
            "gesture_rules",
            vec![FacetDimensionSpec::new(
                "cat",
                i18n::tr_zh("触发方式"),
                "all",
                self.control_pages.gesture_filter_cat,
                opts,
            )],
            FacetBarMode::ExceptionOnlyWithMenu,
            BTN_H_COMPACT,
            pal,
            cx,
            Rc::new(|_dim_id, val, this, _window, cx| {
                this.control_pages.gesture_filter_cat = match val.as_str() {
                    "right" => "right",
                    "shape" => "shape",
                    "rocker" => "rocker",
                    "suffix" => "suffix",
                    "middle" => "middle",
                    "xbutton" => "xbutton",
                    "edge" => "edge",
                    "wheel" => "wheel",
                    _ => "all",
                };
                cx.notify();
            }),
        )
    }

    /// 统一计算当前目标 Profile 的分层继承筛选、分类筛选、关键词搜索与全局继承列表
    pub(super) fn prepare_gesture_rules_table_view(
        &self,
        active_profile_name: &str,
        mappings: &[Value],
    ) -> GestureRulesTableView {
        let global_mappings: Vec<Value> = self
            .control_pages.gesture_profiles
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some("default"))
            .and_then(|p| p.get("mappings"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let inherit_filter = if active_profile_name == "default" {
            "all".to_string()
        } else {
            self.ui_strings
                .get("gst_inherit_filter")
                .cloned()
                .unwrap_or_else(|| "all".to_string())
        };
        let inherit_summary =
            compute_inheritance_summary_counts(active_profile_name, mappings, &global_mappings);
        let search_q = self.control_pages.gesture_search_query.trim().to_ascii_lowercase();
        let filter_cat = self.control_pages.gesture_filter_cat;
        let matches_cat_and_search = |m: &Value| -> bool {
            let code = m.get("gestureCode").and_then(Value::as_str).unwrap_or("");
            if !gesture_mapping_matches_category(code, filter_cat) {
                return false;
            }
            if search_q.is_empty() {
                return true;
            }
            let action = m.get("action").unwrap_or(&Value::Null);
            let (aname, abdg, adet) = format_gesture_action_summary(action, &self.domains);
            let adesc = localize_gesture_preset_text(
                action.get("description").and_then(Value::as_str).unwrap_or(""),
            );
            let (pfx, track) = self.format_gesture_code_pretty_with_shapes(code);
            code.to_ascii_lowercase().contains(&search_q)
                || pfx.to_ascii_lowercase().contains(&search_q)
                || track.to_ascii_lowercase().contains(&search_q)
                || aname.to_ascii_lowercase().contains(&search_q)
                || abdg.to_ascii_lowercase().contains(&search_q)
                || adet.to_ascii_lowercase().contains(&search_q)
                || adesc.to_ascii_lowercase().contains(&search_q)
        };
        let filtered_mappings: Vec<(usize, Value)> = mappings
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                let st = classify_app_mapping_inheritance(active_profile_name, m, &global_mappings);
                inheritance_filter_matches(st, &inherit_filter) && matches_cat_and_search(m)
            })
            .map(|(i, m)| (i, m.clone()))
            .collect();
        let inherited_filtered: Vec<Value> =
            collect_inherited_global_mappings(active_profile_name, mappings, &global_mappings)
                .into_iter()
                .filter(|m| matches_cat_and_search(m))
                .collect();

        GestureRulesTableView {
            global_mappings,
            inherit_filter,
            inherit_summary,
            filtered_mappings,
            inherited_filtered,
        }
    }

    /// 消费 `gesture_shapes` 私有异步回包队列（listShapes / saveCustomShape / deleteCustomShape）
    pub(super) fn drain_gesture_shapes_async(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<(String, Value)> = GESTURE_SHAPES_ASYNC_QUEUE
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .map(|mut g| g.drain(..).collect())
            .unwrap_or_default();

        for (tag, val) in items {
            if tag == "gst_shapes_list" {
                self.control_pages.gesture_shapes_state.loading = false;
                self.control_pages.gesture_shapes_state.loaded = true;
                if let Some(arr) = val.get("builtin").and_then(Value::as_array) {
                    let parsed: Vec<GestureShapeItem> = arr
                        .iter()
                        .filter_map(|item| parse_shape_item_from_json(item, true))
                        .collect();
                    if !parsed.is_empty() {
                        self.control_pages.gesture_shapes_state.builtin_shapes = parsed;
                    }
                }
                if let Some(arr) = val.get("custom").and_then(Value::as_array) {
                    self.control_pages.gesture_shapes_state.custom_shapes = arr
                        .iter()
                        .filter_map(|item| parse_shape_item_from_json(item, false))
                        .collect();
                }
            } else if tag == "gst_shape_save" {
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    if let Some(shape) = val
                        .get("shape")
                        .and_then(|s| parse_shape_item_from_json(s, false))
                    {
                        let code_new = shape.code.clone();
                        let name_new = shape.name.clone();
                        if let Some(pos) = self
                            .control_pages.gesture_shapes_state
                            .custom_shapes
                            .iter()
                            .position(|x| x.id == shape.id)
                        {
                            self.control_pages.gesture_shapes_state.custom_shapes[pos] = shape;
                        } else {
                            self.control_pages.gesture_shapes_state.custom_shapes.push(shape);
                        }
                        if let Some(code_inp) = self.inputs.text_inputs.get("gst-edit-code").cloned() {
                            let cur = code_inp.read(cx).value().to_string();
                            let (edge, btn, mods, _) = parse_gesture_code_parts(&cur);
                            let next_code = rebuild_gesture_code(
                                edge,
                                btn,
                                &mods,
                                &code_new.to_ascii_uppercase(),
                                None,
                            );
                            code_inp.update(cx, |s, cx| s.set_value(next_code, window, cx));
                        }
                        if let Some(name_inp) = self.inputs.text_inputs.get("gst-custom-shape-name").cloned() {
                            name_inp.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        self.control_pages.gesture_shapes_state.draw_points.clear();
                        self.control_pages.gesture_shapes_state.normalized_preview.clear();
                        self.control_pages.gesture_shapes_state.recorder_open = false;
                        self.toast_text = Some((
                            i18n::tr_zh_fmt_str(
                                "已保存自定义形状「{{name}}」并填入当前手势",
                                &[("name", &name_new)],
                            ),
                            false,
                        ));
                    }
                } else {
                    let err = val
                        .get("error")
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| i18n::tr_zh_str("保存自定义形状失败，请重新绘制后重试"));
                    self.toast_text = Some((err, true));
                }
            } else if tag == "gst_shape_delete" {
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    if let Some(del_id) = val.get("deletedId").and_then(Value::as_str) {
                        self.control_pages.gesture_shapes_state
                            .custom_shapes
                            .retain(|s| !s.id.eq_ignore_ascii_case(del_id));
                    }
                    self.toast_text = Some((i18n::tr_zh_str("已删除该自定义形状"), false));
                } else {
                    self.toast_text = Some((i18n::tr_zh_str("删除自定义形状失败"), true));
                }
            }
        }
    }

    /// 按需向后端拉取内置与用户自定义形状列表
    pub(super) fn ensure_gesture_shapes_loaded(&mut self, _cx: &mut Context<Self>) {
        if self.control_pages.gesture_shapes_state.loaded || self.control_pages.gesture_shapes_state.loading || !is_ipc_connected() {
            return;
        }
        self.control_pages.gesture_shapes_state.loading = true;
        let dirty = self.async_dirty.clone();
        call_rpc("settings", "gesture.listShapes", json!({}), move |v| {
            push_shapes_async("gst_shapes_list", v, &dirty);
        });
        self.notify_async_dirty();
    }

    /// 查找指定 `SHAPE:*` 编码对应的 32 点预览坐标与可读名称
    pub(super) fn find_shape_preview_info(&self, code: &str) -> Option<(String, Vec<(f32, f32)>)> {
        let shape_id = extract_shape_id(code)?;
        if let Some(item) = self
            .control_pages.gesture_shapes_state
            .builtin_shapes
            .iter()
            .find(|s| s.id.eq_ignore_ascii_case(&shape_id))
        {
            let name = builtin_shape_display_name(&item.id).unwrap_or_else(|| item.name.clone());
            return Some((name, item.points.clone()));
        }
        if let Some(item) = self
            .control_pages.gesture_shapes_state
            .custom_shapes
            .iter()
            .find(|s| s.id.eq_ignore_ascii_case(&shape_id))
        {
            return Some((item.name.clone(), item.points.clone()));
        }
        None
    }

    /// 统一手势轨迹缩略/演播室预览（对 `SHAPE:*` 自动渲染 32 点矢量轮廓，其余沿用方向手势演播室）
    pub(super) fn render_gesture_code_or_shape_preview(
        &self,
        id: SharedString,
        code: &str,
        opts: GesturePreviewOptions,
        pal: GpuiPalette,
    ) -> Div {
        if let Some((_, pts)) = self.find_shape_preview_info(code) {
            return render_named_shape_preview(
                id,
                pts,
                opts.width,
                opts.height,
                opts.dimmed,
                opts.highlighted,
                pal,
            );
        }
        render_gesture_stroke_preview(id, code, opts, pal)
    }

    /// 美化显示手势编码（对自定义 `SHAPE:custom_*` 自动解析真实名称）
    pub(super) fn format_gesture_code_pretty_with_shapes(&self, code: &str) -> (String, String) {
        let (pfx, track) = format_gesture_code_pretty(code);
        if let Some((shape_name, _)) = self.find_shape_preview_info(code) {
            return (pfx, shape_name);
        }
        (pfx, track)
    }

    /// 编辑器内嵌「几何 / 自由形状轨迹库 + 手绘录制新形状画板」面板
    pub(super) fn render_gesture_shape_library_section(
        &mut self,
        code_inp: &gpui_kit::Entity<gpui_kit::component::input::InputState>,
        cur_code: &str,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.ensure_gesture_shapes_loaded(cx);
        let shape_name_inp = self.get_or_create_input(
            "gst-custom-shape-name",
            &i18n::tr_zh_str("新形状名称（如 星形 / 闪电 / 螺旋）"),
            window,
            cx,
        );
        let active_shape_id = extract_shape_id(cur_code);
        let is_open = self.control_pages.gesture_shapes_state.library_open || active_shape_id.is_some();
        let recorder_open = self.control_pages.gesture_shapes_state.recorder_open;
        let builtin_snap = self.control_pages.gesture_shapes_state.builtin_shapes.clone();
        let custom_snap = self.control_pages.gesture_shapes_state.custom_shapes.clone();
        let draw_pts_snap = self.control_pages.gesture_shapes_state.draw_points.clone();
        let norm_prev_snap = self.control_pages.gesture_shapes_state.normalized_preview.clone();
        let is_drawing = self.control_pages.gesture_shapes_state.drawing;
        let origin_paint = self.control_pages.gesture_shapes_state.canvas_origin.clone();
        let origin_down_l = self.control_pages.gesture_shapes_state.canvas_origin.clone();
        let origin_down_r = self.control_pages.gesture_shapes_state.canvas_origin.clone();
        let origin_move = self.control_pages.gesture_shapes_state.canvas_origin.clone();
        let cin_builtin = code_inp.clone();
        let cin_custom = code_inp.clone();

        v_flex()
            .w_full()
            .flex_shrink_0()
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(if active_shape_id.is_some() {
                pal.accent_border
            } else {
                pal.border_hairline
            })
            .gap(px(9.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg("sparkles", 14.0).text_color(if active_shape_id.is_some() {
                                pal.accent_text
                            } else {
                                pal.text_secondary
                            }))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("几何 / 自由形状轨迹库")),
                            )
                            .when_some(active_shape_id.clone(), |r, sid| {
                                let label = self
                                    .find_shape_preview_info(&format!("SHAPE:{sid}"))
                                    .map(|(n, _)| n)
                                    .unwrap_or(sid);
                                r.child(micro_tag(label, true, pal))
                            }),
                    )
                    .child(
                        std_button(
                            "gst-shapes-lib-toggle",
                            if is_open {
                                i18n::tr_zh_str("收起形状库")
                            } else {
                                i18n::tr_zh_str("选择几何 / 自由形状")
                            },
                            BTN_H_COMPACT,
                        )
                        .ghost()
                        .icon(t3k_btn_icon(if is_open { "chevron-up" } else { "chevron-down" }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.control_pages.gesture_shapes_state.library_open = !this.control_pages.gesture_shapes_state.library_open;
                            cx.notify();
                        })),
                    ),
            )
            .when(is_open, |card| {
                let shape_name_for_save = shape_name_inp.clone();
                card.child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(i18n::tr_zh_str("点选内置几何图形，或手绘一笔自定义自由形状（基于 32 点 $1 形状引擎精准匹配）")),
                )
                // 内置 6 类几何形状卡片（3 列对齐）
                .child(
                    v_flex().w_full().gap(px(6.0)).children(
                        builtin_snap.chunks(3).enumerate().map(|(ri, chunk)| {
                            let pad = 3usize.saturating_sub(chunk.len());
                            h_dir()
                                .w_full()
                                .gap(px(6.0))
                                .children(chunk.iter().enumerate().map(|(ci, item)| {
                                    let sel = active_shape_id.as_deref() == Some(item.id.as_str());
                                    let target_code = item.code.clone();
                                    let disp_name = builtin_shape_display_name(&item.id)
                                        .unwrap_or_else(|| item.name.clone());
                                    let cin = cin_builtin.clone();
                                    v_flex()
                                        .id(SharedString::from(format!("gst-shape-bi-{ri}-{ci}")))
                                        .flex_1()
                                        .min_w_0()
                                        .p(px(8.0))
                                        .rounded(px(8.0))
                                        .gap(px(5.0))
                                        .items_center()
                                        .cursor_pointer()
                                        .border_1()
                                        .border_color(if sel { pal.accent_border } else { pal.border_hairline })
                                        .bg(if sel { pal.accent_soft } else { pal.surface_elevated })
                                        .hover(move |s| s.bg(if sel { pal.accent_soft } else { pal.wash }))
                                        .on_click(cx.listener(move |_, _, window, cx| {
                                            let cur = cin.read(cx).value().to_string();
                                            let (edge, btn, mods, _) = parse_gesture_code_parts(&cur);
                                            let next = rebuild_gesture_code(
                                                edge,
                                                btn,
                                                &mods,
                                                &target_code.to_ascii_uppercase(),
                                                None,
                                            );
                                            cin.update(cx, |s, cx| s.set_value(next, window, cx));
                                            cx.notify();
                                        }))
                                        .child(render_named_shape_preview(
                                            SharedString::from(format!("gst-shape-prev-bi-{}", item.id)),
                                            item.points.clone(),
                                            48.0,
                                            40.0,
                                            false,
                                            sel,
                                            pal,
                                        ))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(if sel { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                .text_color(if sel { pal.accent_text } else { pal.text_primary })
                                                .truncate()
                                                .child(disp_name),
                                        )
                                }))
                                .children((0..pad).map(|_| div().flex_1().min_w_0()))
                        }),
                    ),
                )
                // 用户自定义形状列表
                .when(!custom_snap.is_empty(), |box_c| {
                    box_c.child(flat_divider(pal)).child(
                        v_flex()
                            .w_full()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("我的自定义形状")),
                            )
                            .child(
                                h_dir().w_full().flex_wrap().gap(px(6.0)).children(
                                    custom_snap.iter().enumerate().map(|(ci, item)| {
                                        let sel = active_shape_id.as_deref() == Some(item.id.as_str());
                                        let target_code = item.code.clone();
                                        let del_id = item.id.clone();
                                        let cin = cin_custom.clone();
                                        h_dir()
                                            .id(SharedString::from(format!("gst-shape-cu-{ci}")))
                                            .px(px(8.0))
                                            .py(px(5.0))
                                            .rounded(px(8.0))
                                            .gap(px(6.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .border_1()
                                            .border_color(if sel { pal.accent_border } else { pal.border_hairline })
                                            .bg(if sel { pal.accent_soft } else { pal.surface_elevated })
                                            .hover(move |s| s.bg(if sel { pal.accent_soft } else { pal.wash }))
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let cur = cin.read(cx).value().to_string();
                                                let (edge, btn, mods, _) = parse_gesture_code_parts(&cur);
                                                let next = rebuild_gesture_code(
                                                    edge,
                                                    btn,
                                                    &mods,
                                                    &target_code.to_ascii_uppercase(),
                                                    None,
                                                );
                                                cin.update(cx, |s, cx| s.set_value(next, window, cx));
                                                cx.notify();
                                            }))
                                            .child(render_named_shape_preview(
                                                SharedString::from(format!("gst-shape-prev-cu-{}", item.id)),
                                                item.points.clone(),
                                                34.0,
                                                28.0,
                                                false,
                                                sel,
                                                pal,
                                            ))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if sel { pal.accent_text } else { pal.text_primary })
                                                    .child(item.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                    .child(
                                                        icon_button(
                                                            SharedString::from(format!("gst-shape-del-{ci}")),
                                                            "trash-2",
                                                            i18n::tr_zh_str("删除此自定义形状"),
                                                            20.0,
                                                        )
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if is_ipc_connected() {
                                                                let dirty = this.async_dirty.clone();
                                                                call_rpc(
                                                                    "settings",
                                                                    "gesture.deleteCustomShape",
                                                                    json!({ "id": del_id }),
                                                                    move |v| push_shapes_async("gst_shape_delete", v, &dirty),
                                                                );
                                                                this.notify_async_dirty();
                                                            } else {
                                                                this.control_pages.gesture_shapes_state
                                                                    .custom_shapes
                                                                    .retain(|s| s.id != del_id);
                                                                cx.notify();
                                                            }
                                                        })),
                                                    ),
                                            )
                                    }),
                                ),
                            ),
                    )
                })
                // 手绘新形状画板开关与画布
                .child(flat_divider(pal))
                .child(
                    h_dir()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(i18n::tr_zh_str("手绘自定义新形状")),
                        )
                        .child(
                            std_button(
                                "gst-shape-rec-toggle",
                                if recorder_open {
                                    i18n::tr_zh_str("收起手绘画板")
                                } else {
                                    i18n::tr_zh_str("手绘录制新形状")
                                },
                                BTN_H_COMPACT,
                            )
                            .outline()
                            .icon(t3k_btn_icon("pencil"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.control_pages.gesture_shapes_state.recorder_open = !this.control_pages.gesture_shapes_state.recorder_open;
                                cx.notify();
                            })),
                        ),
                )
                .when(recorder_open, |box_c| {
                    let draw_pts_empty = draw_pts_snap.is_empty();
                    let finish_draw = |this: &mut SettingsAppView, cx: &mut Context<SettingsAppView>| {
                        if !this.control_pages.gesture_shapes_state.drawing {
                            return;
                        }
                        this.control_pages.gesture_shapes_state.drawing = false;
                        this.control_pages.gesture_shapes_state.normalized_preview =
                            resample_and_normalize_shape_32(&this.control_pages.gesture_shapes_state.draw_points);
                        cx.notify();
                    };
                    box_c.child(
                        v_flex()
                            .w_full()
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(if is_drawing { pal.accent } else { pal.border_subtle })
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("gst-custom-shape-canvas")
                                    .relative()
                                    .w_full()
                                    .h(px(136.0))
                                    .rounded(px(8.0))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(if is_drawing { pal.accent } else { pal.border_hairline })
                                    .overflow_hidden()
                                    .cursor_crosshair()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            let (ox, oy) = origin_down_l.get();
                                            let pt = (f32::from(ev.position.x) - ox, f32::from(ev.position.y) - oy);
                                            this.control_pages.gesture_shapes_state.drawing = true;
                                            this.control_pages.gesture_shapes_state.draw_points.clear();
                                            this.control_pages.gesture_shapes_state.draw_points.push(pt);
                                            this.control_pages.gesture_shapes_state.normalized_preview.clear();
                                            cx.notify();
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            let (ox, oy) = origin_down_r.get();
                                            let pt = (f32::from(ev.position.x) - ox, f32::from(ev.position.y) - oy);
                                            this.control_pages.gesture_shapes_state.drawing = true;
                                            this.control_pages.gesture_shapes_state.draw_points.clear();
                                            this.control_pages.gesture_shapes_state.draw_points.push(pt);
                                            this.control_pages.gesture_shapes_state.normalized_preview.clear();
                                            cx.notify();
                                        }),
                                    )
                                    .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                                        if !this.control_pages.gesture_shapes_state.drawing {
                                            return;
                                        }
                                        let (ox, oy) = origin_move.get();
                                        let pt = (f32::from(ev.position.x) - ox, f32::from(ev.position.y) - oy);
                                        if let Some(&last) = this.control_pages.gesture_shapes_state.draw_points.last() {
                                            if (pt.0 - last.0).hypot(pt.1 - last.1) < 3.0 {
                                                return;
                                            }
                                        }
                                        if this.control_pages.gesture_shapes_state.draw_points.len() < 400 {
                                            this.control_pages.gesture_shapes_state.draw_points.push(pt);
                                        }
                                        cx.notify();
                                    }))
                                    .on_mouse_up(MouseButton::Left, cx.listener(move |this, _, _, cx| finish_draw(this, cx)))
                                    .on_mouse_up(MouseButton::Right, cx.listener(move |this, _, _, cx| finish_draw(this, cx)))
                                    .on_mouse_up_out(MouseButton::Left, cx.listener(move |this, _, _, cx| finish_draw(this, cx)))
                                    .on_mouse_up_out(MouseButton::Right, cx.listener(move |this, _, _, cx| finish_draw(this, cx)))
                                    .child(
                                        canvas(
                                            |_b, _w, _cx| (),
                                            move |bounds: Bounds<Pixels>, _, window, _cx| {
                                                let x0 = f32::from(bounds.origin.x);
                                                let y0 = f32::from(bounds.origin.y);
                                                origin_paint.set((x0, y0));
                                                if draw_pts_snap.len() >= 2 {
                                                    paint_shape_polyline(
                                                        window,
                                                        x0,
                                                        y0,
                                                        &draw_pts_snap,
                                                        6.0,
                                                        hex_alpha(pal.accent_hex, 0x30),
                                                    );
                                                    paint_shape_polyline(window, x0, y0, &draw_pts_snap, 2.6, pal.accent);
                                                    let (sx, sy) = draw_pts_snap[0];
                                                    paint_shape_dot(window, x0 + sx, y0 + sy, 4.0, pal.accent);
                                                }
                                            },
                                        )
                                        .size_full(),
                                    )
                                    .when(draw_pts_empty, |stage| {
                                        stage.child(
                                            v_flex()
                                                .absolute()
                                                .inset_0()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(4.0))
                                                .child(lucide_svg("pencil", 16.0).text_color(pal.text_muted))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_str("按住左键或右键在此一笔绘制任意自定义形状")),
                                                ),
                                        )
                                    }),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(t3k_input(&shape_name_inp, BTN_H_COMPACT).cleanable(true)))
                                    .child(
                                        std_button("gst-shape-rec-clear", i18n::tr_zh_str("清空重画"), BTN_H_COMPACT)
                                            .ghost()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.control_pages.gesture_shapes_state.drawing = false;
                                                this.control_pages.gesture_shapes_state.draw_points.clear();
                                                this.control_pages.gesture_shapes_state.normalized_preview.clear();
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        std_button("gst-shape-rec-save", i18n::tr_zh_str("保存并选用"), BTN_H_COMPACT)
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .disabled(norm_prev_snap.len() < 4)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let nm = shape_name_for_save.read(cx).value().trim().to_string();
                                                if nm.is_empty() {
                                                    this.toast_text = Some((i18n::tr_zh_str("请为自定义形状输入名称"), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                let pts = this.control_pages.gesture_shapes_state.draw_points.clone();
                                                if pts.len() < 4 {
                                                    this.toast_text = Some((i18n::tr_zh_str("请先在画板上完整绘制一笔形状轨迹"), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                if is_ipc_connected() {
                                                    let pts_json: Vec<Value> =
                                                        pts.iter().map(|&(x, y)| json!([x, y])).collect();
                                                    let dirty = this.async_dirty.clone();
                                                    call_rpc(
                                                        "settings",
                                                        "gesture.saveCustomShape",
                                                        json!({ "name": nm, "points": pts_json }),
                                                        move |v| push_shapes_async("gst_shape_save", v, &dirty),
                                                    );
                                                    this.notify_async_dirty();
                                                } else {
                                                    let norm32 = resample_and_normalize_shape_32(&pts);
                                                    let id = format!("custom_{}", now_epoch_ms());
                                                    let code = format!("SHAPE:{id}");
                                                    this.control_pages.gesture_shapes_state.custom_shapes.push(GestureShapeItem {
                                                        id,
                                                        code: code.clone(),
                                                        name: nm,
                                                        builtin: false,
                                                        is_closed_loop: false,
                                                        points: norm32,
                                                    });
                                                    if let Some(ci) = this.inputs.text_inputs.get("gst-edit-code").cloned() {
                                                        ci.update(cx, |s, cx| s.set_value(code, window, cx));
                                                    }
                                                    this.control_pages.gesture_shapes_state.recorder_open = false;
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            ),
                    )
                })
            })
    }

    /// 目标 ①：应用专属 Profile 顶部「分层继承概览与来源筛选栏」（全局默认下不渲染）
    pub(super) fn render_app_inheritance_toolbar(
        &self,
        active_profile_name: &str,
        summary: InheritanceSummaryCounts,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if active_profile_name == "default" {
            return None;
        }
        let cur_filter = self
            .ui_strings
            .get("gst_inherit_filter")
            .cloned()
            .unwrap_or_else(|| "all".to_string());
        let total = summary.app_override + summary.app_disabled + summary.inherited_global;
        let tabs: [(&'static str, String); 4] = [
            (
                "all",
                i18n::tr_zh_fmt_str("全部 ({{count}})", &[("count", &total.to_string())]),
            ),
            (
                "override",
                i18n::tr_zh_fmt_str(
                    "本应用覆盖 ({{count}})",
                    &[("count", &summary.app_override.to_string())],
                ),
            ),
            (
                "inherited",
                i18n::tr_zh_fmt_str(
                    "继承自全局 ({{count}})",
                    &[("count", &summary.inherited_global.to_string())],
                ),
            ),
            (
                "disabled",
                i18n::tr_zh_fmt_str(
                    "本应用已禁用 ({{count}})",
                    &[("count", &summary.app_disabled.to_string())],
                ),
            ),
        ];

        Some(
            h_dir()
                .w_full()
                .px(px(10.0))
                .py(px(7.5))
                .rounded(px(8.0))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_hairline)
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    h_dir()
                        .gap(px(6.0))
                        .items_center()
                        .child(lucide_svg("layers", 13.5).text_color(pal.accent_text))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(i18n::tr_zh_str("本应用规则优先覆写，未定义手势自动继承全局默认；在本应用禁用可精准屏蔽全局手势")),
                        ),
                )
                .child(
                    segmented_track(pal).flex_wrap().children(tabs.iter().map(|(fid, flbl)| {
                        let active = cur_filter == *fid;
                        let next_f = (*fid).to_string();
                        segmented_item(
                            SharedString::from(format!("gst-inh-tab-{fid}")),
                            flbl.clone(),
                            active,
                            23.0,
                            pal,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_strings.insert("gst_inherit_filter".into(), next_f.clone());
                            cx.notify();
                        }))
                    })),
                )
                .into_any_element(),
        )
    }

    /// 目标 ①：本应用覆盖 / 本应用已禁用行的一键「恢复继承」图标按钮（删除本应用条目恢复继承全局）
    pub(super) fn render_rule_restore_inherit_button(
        &self,
        orig_idx: usize,
        state: AppRuleInheritanceState,
        active_profile_name: String,
        mappings: Vec<Value>,
        trigger_states: Value,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let can_restore = matches!(
            state,
            AppRuleInheritanceState::AppOverride { overrides_global: true }
                | AppRuleInheritanceState::AppDisabled { blocks_global: true }
        );
        if !can_restore {
            return None;
        }
        Some(
            icon_button(
                SharedString::from(format!("gst-m-restore-inh-{orig_idx}")),
                "rotate-ccw",
                i18n::tr_zh_str("恢复继承全局（移除本应用覆盖/禁用）"),
                24.0,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let mut next_maps = mappings.clone();
                if orig_idx < next_maps.len() {
                    next_maps.remove(orig_idx);
                }
                this.invoke_host_action_and_refresh(
                    "gesture.updateProfile",
                    json!({
                        "name": active_profile_name,
                        "mappings": next_maps,
                        "triggerStates": trigger_states,
                    }),
                    i18n::tr_zh_str("已恢复继承全局默认规则"),
                    "gesture",
                    cx,
                );
            }))
            .into_any_element(),
        )
    }

    /// 打开编辑器以「覆写」一条继承自全局的规则（预填编码与动作，保持 `gesture_editing_idx = None`，保存即写入本应用覆盖）
    pub(super) fn open_override_global_gesture_editor(
        &mut self,
        global_mapping: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let code = global_mapping
            .get("gestureCode")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let action = global_mapping
            .get("action")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let instant = global_mapping
            .get("instantExecute")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let silent = global_mapping
            .get("silentToast")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // 复用无损回填流程，再将 editing_idx 清为 None，确保保存时作为新覆盖项 upsert 到当前应用 Profile
        self.open_edit_gesture_editor(0, code, action, instant, silent, window, cx);
        self.control_pages.gesture_editing_idx = None;
        cx.notify();
    }

    /// 目标 ①：应用专属 Profile 规则表中的「继承自全局」分组区块（支持一键覆写 / 一键在本应用禁用）
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_inherited_global_rules_section(
        &self,
        active_profile_name: &str,
        app_mappings: &[Value],
        active_trigger_states: &Value,
        inherited_filtered: &[Value],
        inherit_filter: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if active_profile_name == "default"
            || !inheritance_filter_matches(AppRuleInheritanceState::InheritedFromGlobal, inherit_filter)
            || inherited_filtered.is_empty()
        {
            return None;
        }
        let prof_name_owned = active_profile_name.to_string();
        let app_maps_base = app_mappings.to_vec();
        let trigs_base = active_trigger_states.clone();
        let count_str = inherited_filtered.len().to_string();

        Some(
            v_flex()
                .w_full()
                .pt(px(8.0))
                .gap(px(4.0))
                .child(flat_divider(pal))
                .child(
                    h_dir()
                        .w_full()
                        .px(px(6.0))
                        .pt(px(4.0))
                        .pb(px(2.0))
                        .items_center()
                        .gap(px(6.0))
                        .child(lucide_svg("globe", 13.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh_fmt_str(
                                    "以下 {{count}} 条手势无缝继承自全局默认（在本应用直接生效）",
                                    &[("count", &count_str)],
                                )),
                        ),
                )
                .children(inherited_filtered.iter().enumerate().map(|(idx, gm)| {
                    let code = gm.get("gestureCode").and_then(Value::as_str).unwrap_or("").to_string();
                    let action_val = gm.get("action").cloned().unwrap_or_else(|| json!({}));
                    let atype = action_val.get("type").and_then(Value::as_i64).unwrap_or(-1);
                    let (aname, abdg, adet) = format_gesture_action_summary(&action_val, &self.domains);
                    let (pfx, pretty_track) = self.format_gesture_code_pretty_with_shapes(&code);
                    let track_badge = compact_gesture_badge(&pfx, &pretty_track);
                    let gm_override = gm.clone();
                    let gm_block = gm.clone();
                    let prof_blk = prof_name_owned.clone();
                    let maps_blk = app_maps_base.clone();
                    let trigs_blk = trigs_base.clone();
                    let is_hotkey_action =
                        atype == 0 && !adet.is_empty() && adet != i18n::tr_zh_str("未配置按键");
                    let detail_text = if !adet.is_empty() && adet != aname {
                        adet.clone()
                    } else {
                        abdg
                    };

                    h_dir()
                        .id(SharedString::from(format!("gst-inh-row-{idx}")))
                        .w_full()
                        .min_w_0()
                        .px(px(8.0))
                        .py(px(6.5))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .hover(move |s| s.bg(pal.wash))
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(10.0))
                                .items_center()
                                .child(self.render_gesture_code_or_shape_preview(
                                    SharedString::from(format!("gst-inh-prev-{idx}-{code}")),
                                    &code,
                                    GesturePreviewOptions {
                                        width: 64.0,
                                        height: 32.0,
                                        animate: false,
                                        dimmed: false,
                                        highlighted: false,
                                        show_studio_grid: false,
                                    },
                                    pal,
                                ))
                                .child(
                                    div()
                                        .w(px(74.0))
                                        .flex_shrink_0()
                                        .truncate()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(track_badge),
                                )
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(aname),
                                        )
                                        .children(render_inheritance_state_badge(
                                            AppRuleInheritanceState::InheritedFromGlobal,
                                            pal,
                                        ))
                                        .when(is_hotkey_action, |r| {
                                            r.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .py(px(2.0))
                                                    .child(kbd_combo(&adet, pal)),
                                            )
                                        })
                                        .when(!is_hotkey_action && !detail_text.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(detail_text),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(5.0))
                                .items_center()
                                .child(
                                    std_button(
                                        SharedString::from(format!("gst-inh-ov-{idx}")),
                                        i18n::tr_zh_str("覆写"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .icon(t3k_btn_icon("pencil"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_override_global_gesture_editor(&gm_override, window, cx);
                                    })),
                                )
                                .child(
                                    std_button(
                                        SharedString::from(format!("gst-inh-dis-{idx}")),
                                        i18n::tr_zh_str("在本应用禁用"),
                                        BTN_H_COMPACT,
                                    )
                                    .ghost()
                                    .icon(t3k_btn_icon("ban"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next_maps = maps_blk.clone();
                                        let mut blocked = gm_block.clone();
                                        if let Some(obj) = blocked.as_object_mut() {
                                            obj.insert("enabled".into(), json!(false));
                                        }
                                        next_maps.push(blocked);
                                        this.invoke_host_action_and_refresh(
                                            "gesture.updateProfile",
                                            json!({
                                                "name": prof_blk,
                                                "mappings": next_maps,
                                                "triggerStates": trigs_blk,
                                            }),
                                            i18n::tr_zh_str("已在本应用中禁用该全局手势"),
                                            "gesture",
                                            cx,
                                        );
                                    })),
                                ),
                        )
                }))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod gesture_shapes_and_inheritance_tests {
    use super::*;

    #[test]
    fn resample_and_normalize_shape_32_produces_exact_32_points_in_unit_box() {
        let raw: Vec<(f32, f32)> = (0..20)
            .map(|i| (100.0 + i as f32 * 10.0, 200.0 + (i as f32 * 0.3).sin() * 40.0))
            .collect();
        let norm = resample_and_normalize_shape_32(&raw);
        assert_eq!(norm.len(), 32);
        for &(x, y) in &norm {
            assert!((0.07..=0.93).contains(&x));
            assert!((0.07..=0.93).contains(&y));
        }
        assert!(resample_and_normalize_shape_32(&[(10.0, 10.0)]).is_empty());
    }

    #[test]
    fn app_inheritance_classifies_override_disabled_and_inherited_cleanly() {
        let global = vec![
            json!({ "gestureCode": "L", "enabled": true, "action": { "type": 0, "name": "后退" } }),
            json!({ "gestureCode": "R", "enabled": true, "action": { "type": 0, "name": "前进" } }),
            json!({ "gestureCode": "D-R", "enabled": true, "action": { "type": 0, "name": "关闭标签" } }),
            json!({ "gestureCode": "U", "enabled": false, "action": { "type": 2, "name": "最大化" } }),
        ];
        let app = vec![
            json!({ "gestureCode": "D-R", "enabled": true, "action": { "type": 0, "name": "粘贴" } }),
            json!({ "gestureCode": "R", "enabled": false, "action": { "type": 0, "name": "前进" } }),
        ];

        assert_eq!(
            classify_app_mapping_inheritance("browser", &app[0], &global),
            AppRuleInheritanceState::AppOverride { overrides_global: true }
        );
        assert_eq!(
            classify_app_mapping_inheritance("browser", &app[1], &global),
            AppRuleInheritanceState::AppDisabled { blocks_global: true }
        );
        let inherited = collect_inherited_global_mappings("browser", &app, &global);
        assert_eq!(inherited.len(), 1);
        assert_eq!(inherited[0]["gestureCode"], "L");

        let summary = compute_inheritance_summary_counts("browser", &app, &global);
        assert_eq!(summary.app_override, 1);
        assert_eq!(summary.app_disabled, 1);
        assert_eq!(summary.inherited_global, 1);
    }
}
