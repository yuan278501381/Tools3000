//! UIA/MSAA 控件语义分级、路径节点评估与工业 CAD / 巨型虚拟网格安全降级策略 (`element_detector/policy.rs`)。
//!
//! 1:1 对齐 `main:src/capture/ElementHierarchyPolicy.h` 剩余纯算法规则（零 COM/Win32 运行时依赖）。

use t3k_graphics::RectI;

use super::{DetectedCandidateKind, HIERARCHY_MIN_CANDIDATE_EDGE_PX, uia_control_type};

pub const HIERARCHY_DUAL_AXIS_CLIP_MIN_VISIBLE_PCT: i64 = 35;

/// 判断 UIA `ControlTypeId` 是否为交互式叶控件。
#[inline]
pub const fn is_interactive_leaf_uia_control_type(ctrl_type: i32) -> bool {
    matches!(
        ctrl_type,
        uia_control_type::BUTTON
            | uia_control_type::SPLIT_BUTTON
            | uia_control_type::HYPERLINK
            | uia_control_type::CHECK_BOX
            | uia_control_type::RADIO_BUTTON
            | uia_control_type::EDIT
            | uia_control_type::COMBO_BOX
            | uia_control_type::TAB_ITEM
            | uia_control_type::LIST_ITEM
            | uia_control_type::TREE_ITEM
            | uia_control_type::MENU_ITEM
            | uia_control_type::IMAGE
            | uia_control_type::DATA_ITEM
            | uia_control_type::SLIDER
            | uia_control_type::HEADER_ITEM
    )
}

/// 判断 UIA `ControlTypeId` 是否为具体叶控件（交互叶控件或文本节点）。
#[inline]
pub const fn is_concrete_leaf_uia_control_type(ctrl_type: i32) -> bool {
    is_interactive_leaf_uia_control_type(ctrl_type) || ctrl_type == uia_control_type::TEXT
}

/// 判断 UIA `ControlTypeId` 是否为语义结构容器。
#[inline]
pub const fn is_semantic_structural_container_control_type(ctrl_type: i32) -> bool {
    matches!(
        ctrl_type,
        uia_control_type::LIST
            | uia_control_type::TABLE
            | uia_control_type::DATA_GRID
            | uia_control_type::TREE
            | uia_control_type::TAB
            | uia_control_type::TOOL_BAR
            | uia_control_type::MENU_BAR
            | uia_control_type::MENU
            | uia_control_type::HEADER
            | uia_control_type::STATUS_BAR
            | uia_control_type::TITLE_BAR
            | uia_control_type::APP_BAR
    )
}

/// 判断 UIA `ControlTypeId` 是否为通用布局/文档容器。
#[inline]
pub const fn is_generic_container_uia_control_type(ctrl_type: i32) -> bool {
    matches!(
        ctrl_type,
        uia_control_type::GROUP
            | uia_control_type::PANE
            | uia_control_type::CUSTOM
            | uia_control_type::DOCUMENT
    )
}

/// 识别可直接切入网页/文档内容树的原生渲染子窗口类名（跳过 6~8 层浏览器外框）。
#[inline]
pub fn is_preferred_browser_content_child_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Chrome_RenderWidgetHostHWND"
            | "Internet Explorer_Server"
            | "MozillaCompositorWindowClass"
    )
}

/// 判定点是否在矩形及指定像素容差范围内。
#[inline]
pub const fn is_point_near_rect(rc: RectI, pt: (i32, i32), tol_px: i32) -> bool {
    pt.0 >= rc.left - tol_px
        && pt.0 <= rc.right + tol_px
        && pt.1 >= rc.top - tol_px
        && pt.1 <= rc.bottom + tol_px
}

/// 按 UIA 控件类型与最短边计算自适应逻辑圆角半径。
#[inline]
pub fn resolve_uia_control_corner_radius(rc: RectI, ctrl_type: i32) -> f32 {
    if ctrl_type == uia_control_type::WINDOW {
        return 8.0;
    }
    let min_edge = rc.width().min(rc.height());
    if min_edge <= 48 {
        4.0
    } else if min_edge <= 160 {
        5.0
    } else {
        6.0
    }
}

/// 将标准 Win32 MSAA `ROLE_SYSTEM_*` 角色数值映射为等价 UIA ControlTypeId。
#[inline]
pub const fn map_msaa_role_id_to_uia_control_type(role: i32) -> i32 {
    match role {
        0x2B | 0x38 | 0x39 | 0x3A | 0x40 => uia_control_type::BUTTON,
        0x3E => uia_control_type::SPLIT_BUTTON,
        0x1E => uia_control_type::HYPERLINK,
        0x2C => uia_control_type::CHECK_BOX,
        0x2D => uia_control_type::RADIO_BUTTON,
        0x2A => uia_control_type::EDIT,
        0x29 => uia_control_type::TEXT,
        0x2E | 0x2F => uia_control_type::COMBO_BOX,
        0x28 => uia_control_type::IMAGE,
        0x21 => uia_control_type::LIST,
        0x22 => uia_control_type::LIST_ITEM,
        0x23 => uia_control_type::TREE,
        0x24 => uia_control_type::TREE_ITEM,
        0x3C => uia_control_type::TAB,
        0x25 => uia_control_type::TAB_ITEM,
        0x0C => uia_control_type::MENU_ITEM,
        0x0B => uia_control_type::MENU,
        0x02 => uia_control_type::MENU_BAR,
        0x16 => uia_control_type::TOOL_BAR,
        0x17 => uia_control_type::STATUS_BAR,
        0x01 => uia_control_type::TITLE_BAR,
        0x18 => uia_control_type::TABLE,
        0x1D => uia_control_type::DATA_ITEM,
        0x33 => uia_control_type::SLIDER,
        0x0F => uia_control_type::DOCUMENT,
        0x14 => uia_control_type::GROUP,
        0x09 => uia_control_type::WINDOW,
        _ => uia_control_type::PANE,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UiaPathNodePolicyInput {
    pub screen_rect: RectI,
    pub control_type: i32,
    pub has_name: bool,
    pub has_visual_border: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UiaPathNodePolicyDecision {
    pub keep: bool,
    pub local_rect: RectI,
    pub z_priority: i32,
    pub is_container_fallback: bool,
}

#[inline]
pub const fn intersect_rect_i(a: RectI, b: RectI) -> RectI {
    RectI::new(
        if a.left > b.left { a.left } else { b.left },
        if a.top > b.top { a.top } else { b.top },
        if a.right < b.right { a.right } else { b.right },
        if a.bottom < b.bottom { a.bottom } else { b.bottom },
    )
}

/// 评估单条 UIA 父链节点的保留策略、局部裁剪矩形与语义权重。
pub fn evaluate_uia_path_node_policy(
    input: UiaPathNodePolicyInput,
    virtual_origin: (i32, i32),
    top_local_bounds: RectI,
) -> UiaPathNodePolicyDecision {
    let raw_w = input.screen_rect.width();
    let raw_h = input.screen_rect.height();
    if raw_w <= HIERARCHY_MIN_CANDIDATE_EDGE_PX || raw_h <= HIERARCHY_MIN_CANDIDATE_EDGE_PX {
        return UiaPathNodePolicyDecision::default();
    }

    let raw_local = RectI::new(
        input.screen_rect.left - virtual_origin.0,
        input.screen_rect.top - virtual_origin.1,
        input.screen_rect.right - virtual_origin.0,
        input.screen_rect.bottom - virtual_origin.1,
    );
    let local = intersect_rect_i(raw_local, top_local_bounds);
    let local_w = local.width();
    let local_h = local.height();
    if local_w <= HIERARCHY_MIN_CANDIDATE_EDGE_PX || local_h <= HIERARCHY_MIN_CANDIDATE_EDGE_PX {
        return UiaPathNodePolicyDecision::default();
    }

    let generic_container = is_generic_container_uia_control_type(input.control_type);
    if generic_container {
        let severe_h_clip =
            (local_w as i64) * 100 < (raw_w as i64) * HIERARCHY_DUAL_AXIS_CLIP_MIN_VISIBLE_PCT;
        let severe_v_clip =
            (local_h as i64) * 100 < (raw_h as i64) * HIERARCHY_DUAL_AXIS_CLIP_MIN_VISIBLE_PCT;
        if severe_h_clip && severe_v_clip {
            return UiaPathNodePolicyDecision::default();
        }
    }

    let base_priority = DetectedCandidateKind::UiaElement.default_priority();
    let (bonus, container_fallback) = if is_interactive_leaf_uia_control_type(input.control_type) {
        (14, false)
    } else if input.control_type == uia_control_type::TEXT {
        (9, false)
    } else if is_semantic_structural_container_control_type(input.control_type) {
        (6 + i32::from(input.has_name) * 2, true)
    } else if generic_container {
        (
            i32::from(input.has_visual_border) * 4 + i32::from(input.has_name) * 3,
            true,
        )
    } else {
        (
            i32::from(input.has_name) * 3,
            input.control_type == uia_control_type::WINDOW,
        )
    };

    UiaPathNodePolicyDecision {
        keep: true,
        local_rect: local,
        z_priority: base_priority + bonus,
        is_container_fallback: container_fallback,
    }
}

/// 直达探测摘要（决定是否无需再执行自顶向下 DFS）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DirectProbeSummary {
    pub has_leaf_control: bool,
    pub smallest_area: i64,
    pub valid_node_count: usize,
}

#[inline]
pub fn is_direct_probe_result_sufficient(
    summary: DirectProbeSummary,
    top_window_area: i64,
) -> bool {
    if summary.valid_node_count == 0 || summary.smallest_area <= 0 || top_window_area <= 0 {
        return false;
    }
    let area_fraction = (summary.smallest_area as f64) / (top_window_area as f64);
    if summary.has_leaf_control && area_fraction < 0.85 {
        return true;
    }
    summary.valid_node_count >= 2 && area_fraction < 0.55
}

// ── #448 巨型虚拟网格电子表格与工业 CAD/3D DCC 深层探测安全降级策略 ──────────

fn extract_executable_leaf(process_or_path: &str) -> &str {
    let trimmed = process_or_path.trim();
    match trimmed.rfind(['\\', '/']) {
        Some(idx) => trimmed[idx + 1..].trim(),
        None => trimmed,
    }
}

fn has_caxa_directory_segment(full_path: &str) -> bool {
    let mut rest = full_path;
    while let Some(sep) = rest.find(['\\', '/']) {
        let seg = &rest[..sep];
        if seg.to_ascii_lowercase().contains("caxa") {
            return true;
        }
        rest = &rest[sep + 1..];
    }
    false
}

pub fn is_giant_virtual_grid_class_name(class_name: &str) -> bool {
    class_name.eq_ignore_ascii_case("XLMAIN")
        || class_name.eq_ignore_ascii_case("XLDESK")
        || class_name.eq_ignore_ascii_case("EXCEL7")
}

pub fn is_giant_virtual_grid_process_name(process_name: &str) -> bool {
    let leaf = extract_executable_leaf(process_name);
    leaf.eq_ignore_ascii_case("excel.exe")
        || leaf.eq_ignore_ascii_case("et.exe")
        || leaf.eq_ignore_ascii_case("soffice.bin")
}

pub fn is_unsafe_deep_probe_cad_or_3d_process_name(
    process_name: &str,
    optional_full_path: &str,
) -> bool {
    let leaf = extract_executable_leaf(process_name);
    if leaf.is_empty() {
        return false;
    }
    if leaf.len() >= 4 && leaf[..4].eq_ignore_ascii_case("caxa") {
        return true;
    }
    if leaf.eq_ignore_ascii_case("eb.exe") {
        return has_caxa_directory_segment(process_name)
            || has_caxa_directory_segment(optional_full_path);
    }
    const UNSAFE_CAD_OR_3D_PROCESSES: &[&str] = &[
        "acad.exe",
        "acadlt.exe",
        "sldworks.exe",
        "ugraf.exe",
        "cnext.exe",
        "catstart.exe",
        "zwcad.exe",
        "zw3d.exe",
        "gcad.exe",
        "gstarcad.exe",
        "inventor.exe",
        "revit.exe",
        "navisworks.exe",
        "3dsmax.exe",
        "maya.exe",
        "blender.exe",
        "rhino.exe",
        "xtop.exe",
        "parametric.exe",
        "creoparametric.exe",
        "solidedge.exe",
        "edge.exe",
        "houdini.exe",
        "houdinifx.exe",
        "cinema 4d.exe",
        "zbrush.exe",
    ];
    UNSAFE_CAD_OR_3D_PROCESSES
        .iter()
        .any(|known| leaf.eq_ignore_ascii_case(known))
}

pub fn should_skip_deep_accessibility_probe(
    process_name: &str,
    class_name: &str,
    optional_full_path: &str,
) -> bool {
    is_giant_virtual_grid_class_name(class_name)
        || is_giant_virtual_grid_process_name(process_name)
        || is_unsafe_deep_probe_cad_or_3d_process_name(process_name, optional_full_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cad_and_grid_skip_policy_protects_msedge_and_validates_caxa_eb_path() {
        assert!(should_skip_deep_accessibility_probe("excel.exe", "XLMAIN", ""));
        assert!(should_skip_deep_accessibility_probe("CAXADraft.exe", "", ""));
        assert!(should_skip_deep_accessibility_probe(
            "eb.exe",
            "",
            r"C:\Program Files\CAXA\CAXA CAD 2021\eb.exe"
        ));
        assert!(!should_skip_deep_accessibility_probe(
            "eb.exe",
            "",
            r"C:\Tools\other\eb.exe"
        ));
        assert!(should_skip_deep_accessibility_probe("edge.exe", "", ""));
        assert!(!should_skip_deep_accessibility_probe(
            "msedge.exe",
            "Chrome_WidgetWin_1",
            ""
        ));
    }

    #[test]
    fn uia_path_node_policy_preserves_scrolling_column_and_drops_dual_axis_overflow() {
        let top = RectI::new(0, 0, 1200, 800);
        // 仅纵轴溢出的长网页正文栏必须保留
        let tall_col = evaluate_uia_path_node_policy(
            UiaPathNodePolicyInput {
                screen_rect: RectI::new(200, -1000, 1000, 4000),
                control_type: uia_control_type::GROUP,
                has_name: false,
                has_visual_border: false,
            },
            (0, 0),
            top,
        );
        assert!(tall_col.keep);
        assert_eq!(tall_col.local_rect, RectI::new(200, 0, 1000, 800));

        // 双轴均严重溢出的无限画布应被剔除
        let infinite_map = evaluate_uia_path_node_policy(
            UiaPathNodePolicyInput {
                screen_rect: RectI::new(-5000, -5000, 6000, 6000),
                control_type: uia_control_type::PANE,
                has_name: false,
                has_visual_border: false,
            },
            (0, 0),
            top,
        );
        assert!(!infinite_map.keep);
    }
}
