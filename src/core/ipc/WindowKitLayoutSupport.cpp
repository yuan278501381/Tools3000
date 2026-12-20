// ─────────────────────────────────────────────────────────────────────────────
// core/ipc/WindowKitLayoutSupport.cpp — 窗口管理内置布局模板与旧版布局 ID 映射实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/ipc/WindowKitLayoutSupport.h"

namespace tools3000::core::wk_detail {

std::string mapLegacyBuiltinLayoutId(const std::string& id) {
    if (id == "builtin-columns-2" || id == "preset_columns_2" || id == "preset_columns_3") {
        return "template_columns";
    }
    if (id == "builtin-priority-3" || id == "builtin-focus-split" ||
        id == "preset_ultrawide_121" || id == "preset_priority_grid") {
        return "template_priority_grid";
    }
    if (id == "builtin-grid-2x2" || id == "preset_quad") {
        return "template_grid";
    }
    if (id == "preset_vertical_3") {
        return "template_rows";
    }
    return id;
}

nlohmann::json buildBuiltinZoneLayouts() {
    return nlohmann::json::array({
        {
            {"id", "template_none"},
            {"name", "No layout"},
            {"type", "none"},
            {"builtin", true},
            {"wheelSwitchEnabled", true},
            {"templateKind", "none"},
            {"zoneCount", 0},
            {"showSpacing", false},
            {"gap", 0},
            {"highlightDistance", 20},
            {"defaultHorizontal", false},
            {"defaultVertical", false}
        },
        {
            {"id", "template_focus"},
            {"name", "Focus"},
            {"type", "focus"},
            {"builtin", true},
            {"wheelSwitchEnabled", true},
            {"templateKind", "focus"},
            {"zoneCount", 3},
            {"showSpacing", true},
            {"gap", 16},
            {"highlightDistance", 20},
            {"defaultHorizontal", false},
            {"defaultVertical", false}
        },
        {
            {"id", "template_columns"},
            {"name", "Columns"},
            {"type", "grid"},
            {"builtin", true},
            {"wheelSwitchEnabled", true},
            {"templateKind", "columns"},
            {"zoneCount", 3},
            {"showSpacing", true},
            {"gap", 16},
            {"highlightDistance", 20},
            {"defaultHorizontal", false},
            {"defaultVertical", false},
            {"rows", 1},
            {"columns", 3},
            {"rowPercents", {100}},
            {"colPercents", {33.3, 33.4, 33.3}},
            {"cellMap", {{0, 1, 2}}}
        },
        {
            {"id", "template_rows"},
            {"name", "Rows"},
            {"type", "grid"},
            {"builtin", true},
            {"wheelSwitchEnabled", true},
            {"templateKind", "rows"},
            {"zoneCount", 3},
            {"showSpacing", true},
            {"gap", 16},
            {"highlightDistance", 20},
            {"defaultHorizontal", false},
            {"defaultVertical", true},
            {"rows", 3},
            {"columns", 1},
            {"rowPercents", {33.3, 33.4, 33.3}},
            {"colPercents", {100}},
            {"cellMap", {{0}, {1}, {2}}}
        },
        {
            {"id", "template_grid"},
            {"name", "Grid"},
            {"type", "grid"},
            {"builtin", true},
            {"wheelSwitchEnabled", true},
            {"templateKind", "grid"},
            {"zoneCount", 4},
            {"showSpacing", true},
            {"gap", 16},
            {"highlightDistance", 20},
            {"defaultHorizontal", false},
            {"defaultVertical", false},
            {"rows", 2},
            {"columns", 2},
            {"rowPercents", {50, 50}},
            {"colPercents", {50, 50}},
            {"cellMap", {{0, 1}, {2, 3}}}
        },
        {
            {"id", "template_priority_grid"},
            {"name", "Priority Grid"},
            {"type", "grid"},
            {"builtin", true},
            {"wheelSwitchEnabled", true},
            {"templateKind", "priority_grid"},
            {"zoneCount", 3},
            {"showSpacing", true},
            {"gap", 16},
            {"highlightDistance", 20},
            {"defaultHorizontal", true},
            {"defaultVertical", false},
            {"rows", 1},
            {"columns", 3},
            {"rowPercents", {100}},
            {"colPercents", {25, 50, 25}},
            {"cellMap", {{0, 1, 2}}}
        }
    });
}

}  // namespace tools3000::core::wk_detail
