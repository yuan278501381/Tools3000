// ─────────────────────────────────────────────────────────────────────────────
// core/config_migration.rs — WindowKit 旧版布局配置迁移与内置模板标准名恢复
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::config::{TemplateKind, WindowKitConfig, ZoneLayout, ZoneLayoutType};

/// 将旧版默认 Grid 模板迁移为 2×2 四宫格，并统一恢复内置模板的标准名称。
///
/// 旧版默认 Grid 与 Columns 重复（1×3），或其曾被编辑转成 3 分区 Canvas 时：
/// - 升级为 2×2 四宫格参数化模板；
/// - 保留用户调整过的间距 / 感应距离 / 热键 / 滚轮勾选等字段；
/// - 内置模板名称统一恢复为标准名（例如 Grid），保证本地化显示一致。
pub(crate) fn migrate_legacy_builtin_layouts(cfg: &mut WindowKitConfig) {
    if let Some(grid) = cfg.snap_zones.layouts.iter_mut().find(|layout| {
        if layout.id != "template_grid" || layout.zone_count != 3 {
            return false;
        }
        match layout.layout_type {
            ZoneLayoutType::Grid => layout.rows == 1 && layout.columns == 3,
            ZoneLayoutType::Canvas => layout.zones.len() == 3,
            _ => false,
        }
    }) {
        let show_spacing = grid.show_spacing;
        let gap = grid.gap;
        let highlight_distance = grid.highlight_distance;
        let hotkey_digit = grid.hotkey_digit;
        let wheel_switch_enabled = grid.wheel_switch_enabled;
        let mut upgraded =
            ZoneLayout::from_template(TemplateKind::Grid, 4, show_spacing, gap.unwrap_or(16));
        // 保留原始 Option<i32>：None 表示跟随全局 zone_gap，不能被改写为固定 16px
        upgraded.gap = gap;
        upgraded.highlight_distance = highlight_distance;
        upgraded.hotkey_digit = hotkey_digit;
        upgraded.wheel_switch_enabled = wheel_switch_enabled;
        *grid = upgraded;
    }

    for layout in cfg
        .snap_zones
        .layouts
        .iter_mut()
        .filter(|layout| layout.built_in && layout.template_kind.is_some())
    {
        if let Some(kind) = layout.template_kind {
            layout.name = ZoneLayout::from_template(kind, 0, false, 0).name;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_legacy_grid_and_canvas_grid_restoring_standard_name_and_user_fields() {
        // 旧版 1×3 Grid 模板：升级为 2×2 四宫格，恢复标准名并保留用户字段
        let legacy_grid_raw = r#"{
            "enabled": true,
            "features": { "snapZones": true },
            "snapZones": {
                "activeLayoutId": "template_grid",
                "layouts": [
                    {
                        "id": "template_grid",
                        "name": "My Grid",
                        "type": "grid",
                        "builtin": true,
                        "zoneCount": 3,
                        "showSpacing": false,
                        "gap": 24,
                        "highlightDistance": 32,
                        "hotkeyDigit": 3,
                        "wheelSwitchEnabled": false,
                        "rows": 1,
                        "columns": 3,
                        "rowPercents": [100.0],
                        "colPercents": [33.3, 33.4, 33.3],
                        "cellMap": [[0, 1, 2]]
                    }
                ]
            }
        }"#;
        let cfg = WindowKitConfig::from_json_str(legacy_grid_raw).expect("parse legacy grid");
        let grid = cfg
            .snap_zones
            .layouts
            .iter()
            .find(|layout| layout.id == "template_grid")
            .expect("template_grid present");
        assert_eq!(grid.name, "Grid");
        assert_eq!(grid.layout_type, ZoneLayoutType::Grid);
        assert_eq!((grid.zone_count, grid.rows, grid.columns), (4, 2, 2));
        assert_eq!(grid.cell_child_map, vec![vec![0, 1], vec![2, 3]]);
        assert!(!grid.show_spacing);
        assert_eq!(grid.gap, Some(24));
        assert_eq!(grid.highlight_distance, Some(32));
        assert_eq!(grid.hotkey_digit, Some(3));
        assert!(!grid.wheel_switch_enabled);

        // 旧版 3 分区 Canvas Grid：同样升级并恢复标准名；缺失 gap 时保持 None
        let legacy_canvas_raw = r#"{
            "enabled": true,
            "features": { "snapZones": true },
            "snapZones": {
                "activeLayoutId": "template_grid",
                "layouts": [
                    {
                        "id": "template_grid",
                        "name": "Grid1",
                        "type": "canvas",
                        "builtin": true,
                        "zoneCount": 3,
                        "showSpacing": false,
                        "highlightDistance": 28,
                        "hotkeyDigit": 4,
                        "wheelSwitchEnabled": false,
                        "zones": [
                            { "x": 0.0, "y": 0.0, "width": 0.35, "height": 1.0 },
                            { "x": 0.35, "y": 0.0, "width": 0.32, "height": 1.0 },
                            { "x": 0.67, "y": 0.0, "width": 0.33, "height": 1.0 }
                        ]
                    }
                ]
            }
        }"#;
        let canvas_cfg =
            WindowKitConfig::from_json_str(legacy_canvas_raw).expect("parse legacy canvas grid");
        let canvas_grid = canvas_cfg
            .snap_zones
            .layouts
            .iter()
            .find(|layout| layout.id == "template_grid")
            .expect("template_grid present");
        assert_eq!(canvas_grid.name, "Grid");
        assert_eq!(canvas_grid.layout_type, ZoneLayoutType::Grid);
        assert_eq!(
            (canvas_grid.zone_count, canvas_grid.rows, canvas_grid.columns),
            (4, 2, 2)
        );
        assert_eq!(canvas_grid.gap, None);
        assert!(!canvas_grid.show_spacing);
        assert_eq!(canvas_grid.highlight_distance, Some(28));
        assert_eq!(canvas_grid.hotkey_digit, Some(4));
        assert!(!canvas_grid.wheel_switch_enabled);
    }
}
