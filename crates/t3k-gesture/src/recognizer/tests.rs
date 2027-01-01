use std::f64::consts::PI;

use crate::action::{ActionType, BuiltinCommand, GestureAction, GestureMapping};
use crate::geometry::TrackPoint;
use crate::profile::GestureProfile;
use crate::reinject_guard::TriggerMode;

use super::*;

fn seg_from_angle(dir: Direction, len: f64, angle_deg: f64) -> DirectionSegment {
    let rad = angle_deg * PI / 180.0;
    DirectionSegment::new(dir, len, len * rad.cos(), -len * rad.sin())
}

fn push_line(pts: &mut Vec<TrackPoint>, x0: i32, y0: i32, x1: i32, y1: i32, steps: usize) {
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let p = TrackPoint::new(
            (x0 as f64 + (x1 - x0) as f64 * t).round() as i32,
            (y0 as f64 + (y1 - y0) as f64 * t).round() as i32,
        );
        if pts.last().copied() != Some(p) {
            pts.push(p);
        }
    }
}

#[test]
fn issue_78_preserves_long_diagonal_arm_against_short_cardinal_flanks() {
    // 1. D(20px) - DR(300px) - R(20px): 绝不删掉 300px 主斜臂，应完整保留/收敛为 DR
    let segs1 = vec![
        seg_from_angle(Direction::Down, 20.0, 270.0),
        seg_from_angle(Direction::DownRight, 300.0, 315.0),
        seg_from_angle(Direction::Right, 20.0, 0.0),
    ];
    let res1 = simplify_segments_detailed(segs1, None, 1.0, 22.5, ProfileRecognitionHints::default());
    let dirs1: Vec<Direction> = res1.iter().map(|s| s.dir).collect();
    assert_eq!(dirs1, vec![Direction::DownRight]);

    // 2. D(20px) - DR(300px) - D(20px): 绝不把 300px 主斜臂当 45° 抖动删除！
    let segs2 = vec![
        seg_from_angle(Direction::Down, 20.0, 270.0),
        seg_from_angle(Direction::DownRight, 300.0, 315.0),
        seg_from_angle(Direction::Down, 20.0, 270.0),
    ];
    let res2 = simplify_segments_detailed(segs2, None, 1.0, 22.5, ProfileRecognitionHints::default());
    let dirs2: Vec<Direction> = res2.iter().map(|s| s.dir).collect();
    assert!(
        dirs2.contains(&Direction::DownRight),
        "300px 主斜臂绝不可被删除，实际得到 {dirs2:?}"
    );
    assert_ne!(dirs2, vec![Direction::Down]);

    // 3. D(29px, 254deg) - DL(382px, 211deg) - D(25px, 260deg): 起笔短偏斜吸收 + 保留主斜臂 DL
    let segs3 = vec![
        seg_from_angle(Direction::Down, 29.0, 254.0),
        seg_from_angle(Direction::DownLeft, 382.0, 211.0),
        seg_from_angle(Direction::Down, 25.0, 260.0),
    ];
    let res3 = simplify_segments_detailed(segs3, None, 1.0, 22.5, ProfileRecognitionHints::default());
    let dirs3: Vec<Direction> = res3.iter().map(|s| s.dir).collect();
    assert_eq!(dirs3, vec![Direction::DownLeft]);

    // 4. 共线单笔微弧 D(87px, 297deg) + DR(106px, 308deg): 夹角仅 11deg，绝不强升格为 D-R
    let segs4 = vec![
        seg_from_angle(Direction::Down, 87.0, 297.0),
        seg_from_angle(Direction::DownRight, 106.0, 308.0),
    ];
    let hints = ProfileRecognitionHints {
        active_diagonal_mask: ProfileRecognitionHints::BIT_DR,
    };
    let res4 = simplify_segments_detailed(segs4, None, 1.0, 22.5, hints);
    let dirs4: Vec<Direction> = res4.iter().map(|s| s.dir).collect();
    assert_eq!(dirs4.len(), 1);
    assert_eq!(dirs4[0], Direction::DownRight);
}

#[test]
fn restores_four_segment_smooth_semicircle_arcs_and_hairpin_bends() {
    // 4 段平滑半圆弧：R-DR-DL-L -> R-D-L 等 4 组对称弧线
    assert_eq!(
        simplify_directions(&[
            Direction::Right,
            Direction::DownRight,
            Direction::DownLeft,
            Direction::Left,
        ]),
        vec![Direction::Right, Direction::Down, Direction::Left]
    );
    assert_eq!(
        simplify_directions(&[
            Direction::Left,
            Direction::DownLeft,
            Direction::DownRight,
            Direction::Right,
        ]),
        vec![Direction::Left, Direction::Down, Direction::Right]
    );
    assert_eq!(
        simplify_directions(&[
            Direction::Up,
            Direction::UpRight,
            Direction::DownRight,
            Direction::Down,
        ]),
        vec![Direction::Up, Direction::Right, Direction::Down]
    );

    // 180° 急折发卡弯吸收：L(140) - DR(18) - R(140) - D(140) -> L-R-D
    let hairpin = vec![
        seg_from_angle(Direction::Left, 140.0, 180.0),
        seg_from_angle(Direction::DownRight, 18.0, 315.0),
        seg_from_angle(Direction::Right, 140.0, 0.0),
        seg_from_angle(Direction::Down, 140.0, 270.0),
    ];
    let res = simplify_segments_detailed(hairpin, None, 1.0, 22.5, ProfileRecognitionHints::default());
    let dirs: Vec<Direction> = res.iter().map(|s| s.dir).collect();
    assert_eq!(dirs, vec![Direction::Left, Direction::Right, Direction::Down]);

    // T 形回中点锐角对角过渡吸收：L-R-DL-D -> L-R-D
    let t_shape = vec![
        seg_from_angle(Direction::Left, 130.0, 180.0),
        seg_from_angle(Direction::Right, 110.0, 0.0),
        seg_from_angle(Direction::DownLeft, 30.0, 225.0),
        seg_from_angle(Direction::Down, 120.0, 270.0),
    ];
    let res_t = simplify_segments_detailed(t_shape, None, 1.0, 22.5, ProfileRecognitionHints::default());
    let dirs_t: Vec<Direction> = res_t.iter().map(|s| s.dir).collect();
    assert_eq!(dirs_t, vec![Direction::Left, Direction::Right, Direction::Down]);
}

#[test]
fn resolves_sharp_diagonal_chevrons_v_w_m_and_rejects_asymmetric_hooks() {
    // 1. V 形左笔偏陡（倾角 14° 朝向 DR）+ 右笔 UR -> DR-UR
    let mut v_segs = vec![
        seg_from_angle(Direction::Down, 150.0, 284.0),
        seg_from_angle(Direction::UpRight, 150.0, 45.0),
    ];
    resolve_sharp_diagonal_segments(&mut v_segs);
    assert_eq!(
        v_segs.iter().map(|s| s.dir).collect::<Vec<_>>(),
        vec![Direction::DownRight, Direction::UpRight]
    );

    // 2. 窄印刷体对称 V：D(向右下倾 19°) + U(向右上倾 19°)，总张角 38° >= 36° -> DR-UR
    let mut narrow_v = vec![
        seg_from_angle(Direction::Down, 160.0, 289.0),
        seg_from_angle(Direction::Up, 150.0, 71.0),
    ];
    resolve_sharp_diagonal_segments(&mut narrow_v);
    assert_eq!(
        narrow_v.iter().map(|s| s.dir).collect::<Vec<_>>(),
        vec![Direction::DownRight, Direction::UpRight]
    );

    // 3. 不对称短回钩 D(200px) + U(25px)：两臂比 12.5% < 30%，绝不误升格为 V
    let mut hook = vec![
        seg_from_angle(Direction::Down, 200.0, 289.0),
        seg_from_angle(Direction::Up, 25.0, 71.0),
    ];
    resolve_sharp_diagonal_segments(&mut hook);
    assert_eq!(
        hook.iter().map(|s| s.dir).collect::<Vec<_>>(),
        vec![Direction::Down, Direction::Up]
    );

    // 4. W 形：D(倾14°)-UR-DR-U(倾14°) -> DR-UR-DR-UR
    let mut w_segs = vec![
        seg_from_angle(Direction::Down, 120.0, 284.0),
        seg_from_angle(Direction::UpRight, 120.0, 45.0),
        seg_from_angle(Direction::DownRight, 120.0, 315.0),
        seg_from_angle(Direction::Up, 120.0, 76.0),
    ];
    resolve_sharp_diagonal_segments(&mut w_segs);
    assert_eq!(
        w_segs.iter().map(|s| s.dir).collect::<Vec<_>>(),
        vec![
            Direction::DownRight,
            Direction::UpRight,
            Direction::DownRight,
            Direction::UpRight,
        ]
    );
}

#[test]
fn absorbs_short_head_and_tail_diagonal_skews_and_issue_499_closed_box_overshoot() {
    // 起笔短偏斜 + 收笔微平惯性吸收：D(24) - DL(360) - DR(360, 332°) - R(45, 347°) -> DL-DR
    let skewed = vec![
        seg_from_angle(Direction::Down, 24.0, 255.0),
        seg_from_angle(Direction::DownLeft, 360.0, 225.0),
        seg_from_angle(Direction::DownRight, 360.0, 332.0),
        seg_from_angle(Direction::Right, 45.0, 347.0),
    ];
    let res = simplify_segments_detailed(skewed, None, 1.0, 22.5, ProfileRecognitionHints::default());
    assert_eq!(
        res.iter().map(|s| s.dir).collect::<Vec<_>>(),
        vec![Direction::DownLeft, Direction::DownRight]
    );

    // Issue #499: 闭合矩形 5 段收笔轻微过冲比例裁剪 R(300)-D(200)-L(300)-U(200)-R(40) -> R-D-L-U
    let overshoot_box = vec![
        seg_from_angle(Direction::Right, 300.0, 0.0),
        seg_from_angle(Direction::Down, 200.0, 270.0),
        seg_from_angle(Direction::Left, 300.0, 180.0),
        seg_from_angle(Direction::Up, 200.0, 90.0),
        seg_from_angle(Direction::Right, 40.0, 0.0),
    ];
    let box_res =
        simplify_segments_detailed(overshoot_box, None, 1.0, 22.5, ProfileRecognitionHints::default());
    assert_eq!(
        box_res.iter().map(|s| s.dir).collect::<Vec<_>>(),
        vec![Direction::Right, Direction::Down, Direction::Left, Direction::Up]
    );

    // 非闭合 5 段阶梯 R-D-R-D-R 绝不误裁
    let stairs = vec![
        seg_from_angle(Direction::Right, 200.0, 0.0),
        seg_from_angle(Direction::Down, 200.0, 270.0),
        seg_from_angle(Direction::Right, 200.0, 0.0),
        seg_from_angle(Direction::Down, 200.0, 270.0),
        seg_from_angle(Direction::Right, 200.0, 0.0),
    ];
    let stairs_res =
        simplify_segments_detailed(stairs, None, 1.0, 22.5, ProfileRecognitionHints::default());
    assert_eq!(stairs_res.len(), 5);
}

#[test]
fn polyline_corners_and_refine_code_with_path_rescue_l_without_corrupting_diagonals() {
    // 1. L 形折线应检出显著拐点，并由 refine_code_with_path 从 "D" 补救为 "D-R"
    let mut l_pts = Vec::new();
    push_line(&mut l_pts, 100, 100, 100, 240, 20);
    push_line(&mut l_pts, 100, 240, 145, 240, 10);
    let corners = analyze_polyline_corners(&l_pts, 1.0);
    assert!(corners.significant_corner_count >= 1);
    assert!(corners.max_corner_turn_deg >= 75.0);
    let refined = refine_code_with_path("D", &l_pts, 14, 1.0, ProfileRecognitionHints::default());
    assert_eq!(refined, "D-R");

    // 2. 纯斜线绝不可被 refine_code_with_path 误升级成 "D-R"
    let mut diag_pts = Vec::new();
    push_line(&mut diag_pts, 100, 100, 220, 260, 24);
    let diag_corners = analyze_polyline_corners(&diag_pts, 1.0);
    assert_eq!(diag_corners.significant_corner_count, 0);
    let unchanged = refine_code_with_path("D", &diag_pts, 14, 1.0, ProfileRecognitionHints::default());
    assert_eq!(unchanged, "D");
}

#[test]
fn multi_prototype_shape_matching_supports_arcs_wide_boxes_topology_and_ambiguity_guards() {
    // 1. 平滑半圆弧（Chaikin 原型）命中 R-D-L，且绝不降维命中单段 R
    let mut arc_pts = Vec::new();
    for i in 0..=32 {
        let ang = -PI * 0.5 + PI * (i as f64 / 32.0);
        arc_pts.push(TrackPoint::new(
            (300.0 + 120.0 * ang.cos()).round() as i32,
            (300.0 + 120.0 * ang.sin()).round() as i32,
        ));
    }
    let cands = vec![
        ShapeMatchCandidate {
            code: "R".to_string(),
            bare_direction: "R".to_string(),
        },
        ShapeMatchCandidate {
            code: "R-D-L".to_string(),
            bare_direction: "R-D-L".to_string(),
        },
        ShapeMatchCandidate {
            code: "D-R".to_string(),
            bare_direction: "D-R".to_string(),
        },
    ];
    let compiled = compile_gesture_shape_templates(&cands);
    // 单段 R 必须被跳过
    assert!(compiled.iter().all(|t| t.segment_count >= 2));
    let arc_hit = match_best_compiled_gesture_shape(&arc_pts, &compiled, 72, 14, None, 1.0)
        .expect("smooth semicircle arc should match R-D-L");
    assert_eq!(arc_hit.code, "R-D-L");

    // 2. 宽扁 4:1 闭合矩形通过单位框各向异性归一化准确区分 CW(R-D-L-U) 与 CCW(D-R-U-L)
    let mut wide_cw = Vec::new();
    push_line(&mut wide_cw, 100, 100, 580, 100, 24);
    push_line(&mut wide_cw, 580, 100, 580, 220, 12);
    push_line(&mut wide_cw, 580, 220, 100, 220, 24);
    push_line(&mut wide_cw, 100, 220, 100, 100, 12);
    let box_tpls = compile_gesture_shape_templates(&[
        ShapeMatchCandidate {
            code: "R-D-L-U".to_string(),
            bare_direction: "R-D-L-U".to_string(),
        },
        ShapeMatchCandidate {
            code: "D-R-U-L".to_string(),
            bare_direction: "D-R-U-L".to_string(),
        },
    ]);
    let box_hit = match_best_compiled_gesture_shape(&wide_cw, &box_tpls, 75, 14, None, 1.0)
        .expect("wide 4:1 CW box must match R-D-L-U");
    assert_eq!(box_hit.code, "R-D-L-U");
    assert!(box_hit.similarity_percent >= 85);

    // 3. 拓扑防降维保护：多圈螺旋乱画绝不可降维匹配简单 2 段 D-R
    let mut spiral = Vec::new();
    for i in 0..=120 {
        let theta = 5.0 * PI * (i as f64 / 120.0);
        let r = 40.0 + (i as f64) * 0.8;
        spiral.push(TrackPoint::new(
            (400.0 + r * theta.cos()).round() as i32,
            (400.0 + r * theta.sin()).round() as i32,
        ));
    }
    let simple_tpls = compile_gesture_shape_templates(&[ShapeMatchCandidate {
        code: "D-R".to_string(),
        bare_direction: "D-R".to_string(),
    }]);
    assert!(
        match_best_compiled_gesture_shape(&spiral, &simple_tpls, 55, 14, None, 1.0).is_none(),
        "多圈乱画绝不可借形状匹配降维命中 2 段手势"
    );

    // 4. Top1/Top2 擦边歧义保护：对称轨迹夹在两个候选正中紧贴阈值时宁缺毋滥
    let mut mid_pts = Vec::new();
    push_line(&mut mid_pts, 100, 100, 100, 250, 20);
    push_line(&mut mid_pts, 100, 250, 250, 250, 20);
    let score_dr = compute_gesture_shape_similarity(&mid_pts, "D-R");
    assert!(score_dr >= 90);
    // 构造两个完全对称的候选模板（D-DR 与 D-R-DR 在中分线上得分相同）测试擦边护栏
    let mut sym_pts = Vec::new();
    push_line(&mut sym_pts, 200, 100, 200, 260, 20);
    push_line(&mut sym_pts, 200, 260, 200, 100, 20);
    let sym_cands = vec![
        ShapeMatchCandidate {
            code: "D-UR".to_string(),
            bare_direction: "D-UR".to_string(),
        },
        ShapeMatchCandidate {
            code: "D-UL".to_string(),
            bare_direction: "D-UL".to_string(),
        },
    ];
    let s1 = compute_gesture_shape_similarity(&sym_pts, "D-UR");
    let s2 = compute_gesture_shape_similarity(&sym_pts, "D-UL");
    assert_eq!(s1, s2);
    if s1 >= 52 {
        let mut diag = ShapeMatchDiagnostics::default();
        let res = match_best_gesture_shape(&sym_pts, &sym_cands, s1 - 1, 14, Some(&mut diag), 1.0);
        assert!(res.is_none());
        assert!(diag.rejected_by_ambiguity);
    }
}

#[test]
fn leading_inertia_trim_rescues_brief_startup_kick_and_respects_app_block() {
    // 1. 起笔微惯性修剪：U(22px) - D(180px) - R(160px) -> 修剪掉 22px 起笔命中 D-R
    let segs = vec![
        RecognizedSegmentInfo {
            dir: Direction::Up,
            length: 22.0,
            angle_deg: 90.0,
        },
        RecognizedSegmentInfo {
            dir: Direction::Down,
            length: 180.0,
            angle_deg: 270.0,
        },
        RecognizedSegmentInfo {
            dir: Direction::Right,
            length: 160.0,
            angle_deg: 0.0,
        },
    ];
    let trim = try_trim_leading_inertia(&segs, 1.0).expect("brief leading inertia must trim");
    assert_eq!(trim.trimmed_bare_code, "D-R");
    assert!((trim.trimmed_leading_len - 22.0).abs() < 1e-6);

    // 起笔过长（70px > 38px 且 > 28%）绝不修剪
    let long_lead = vec![
        RecognizedSegmentInfo {
            dir: Direction::Up,
            length: 70.0,
            angle_deg: 90.0,
        },
        RecognizedSegmentInfo {
            dir: Direction::Down,
            length: 180.0,
            angle_deg: 270.0,
        },
        RecognizedSegmentInfo {
            dir: Direction::Right,
            length: 160.0,
            angle_deg: 0.0,
        },
    ];
    assert!(try_trim_leading_inertia(&long_lead, 1.0).is_none());

    // 2. resolve_stroke_mapping 完整串联：精确无 U-D-R -> 惯性修剪命中 D-R
    let mut def = GestureProfile::new("default");
    def.add_mapping(GestureMapping {
        id: "close_tab".to_string(),
        gesture_code: "D-R".to_string(),
        action: GestureAction {
            action_type: ActionType::BuiltinCommand,
            builtin_cmd: BuiltinCommand::CloseTab,
            name: "关闭标签页".to_string(),
            ..GestureAction::default()
        },
        enabled: true,
        instant_execute: false,
        silent_toast: false,
    });

    let resolved = resolve_stroke_mapping(
        None,
        Some(&def),
        "U-D-R",
        "U-D-R",
        "",
        &[],
        Some(&segs),
        100,
        14,
        1.0,
        TriggerMode::RightOnly,
        true,
        None,
        None,
        &[],
    );
    assert!(resolved.is_leading_inertia_trim);
    assert_eq!(resolved.matched_code, "D-R");
    assert_eq!(resolved.trimmed_code, "D-R");
    assert!(resolved.mapping.is_some());

    // 3. 若应用 Profile 显式禁用了 U-D-R，必须立即阻断，绝不被惯性修剪绕过
    let mut app = GestureProfile::new("custom_app");
    app.add_mapping(GestureMapping {
        id: "block_udr".to_string(),
        gesture_code: "U-D-R".to_string(),
        action: GestureAction {
            action_type: ActionType::BuiltinCommand,
            builtin_cmd: BuiltinCommand::NavigateForward,
            name: "前进".to_string(),
            ..GestureAction::default()
        },
        enabled: false,
        instant_execute: false,
        silent_toast: false,
    });
    let blocked = resolve_stroke_mapping(
        Some(&app),
        Some(&def),
        "U-D-R",
        "U-D-R",
        "",
        &[],
        Some(&segs),
        75,
        14,
        1.0,
        TriggerMode::RightOnly,
        true,
        None,
        None,
        &[],
    );
    assert!(blocked.blocked_by_app);
    assert!(blocked.mapping.is_none());
}

#[test]
fn compute_effective_profile_recognition_hints_tracks_active_diagonals_and_app_disable() {
    use crate::action::{ActionType, BuiltinCommand, GestureAction, GestureMapping};
    use crate::profile::GestureProfile;

    let mut def = GestureProfile::new("default");
    def.mappings.push(GestureMapping {
        id: "DR".to_string(),
        enabled: true,
        gesture_code: "DR".to_string(),
        action: GestureAction::builtin("关闭标签页", BuiltinCommand::CloseTab),
        instant_execute: false,
        silent_toast: false,
    });
    def.mappings.push(GestureMapping {
        id: "UL".to_string(),
        enabled: true,
        gesture_code: "UL".to_string(),
        action: GestureAction::builtin("最小化", BuiltinCommand::MinimizeWindow),
        instant_execute: false,
        silent_toast: false,
    });

    let hints_def = compute_effective_profile_recognition_hints(None, Some(&def), "", false);
    assert!(hints_def.has_diagonal(Direction::DownRight));
    assert!(hints_def.has_diagonal(Direction::UpLeft));
    assert!(!hints_def.has_diagonal(Direction::UpRight));

    // 应用级显式禁用 DR 后，DR 位必须被剥离，不污染该应用的正交扇区
    let mut app = GestureProfile::new("demo");
    app.mappings.push(GestureMapping {
        id: "DR".to_string(),
        enabled: false,
        gesture_code: "DR".to_string(),
        action: GestureAction {
            action_type: ActionType::None,
            ..Default::default()
        },
        instant_execute: false,
        silent_toast: false,
    });
    let hints_app = compute_effective_profile_recognition_hints(Some(&app), Some(&def), "", false);
    assert!(!hints_app.has_diagonal(Direction::DownRight));
    assert!(hints_app.has_diagonal(Direction::UpLeft));
}
