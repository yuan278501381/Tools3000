//! `v1.7.25` 正式版全套世界级预置鼠标手势方案、33 款 CAD/EDA/3D 避让名单与无损平滑升级迁移引擎。
//!
//! 严格 1:1 对标 `main` (`v1.7.25`) `src/gesture/GestureProfile.cpp`、`GestureEngine.cpp` 与 `GestureInputPolicy.h`：
//! - 全局默认 `default`：完整 **48 条**预置（首屏黄金橱窗顺序：方向 / 滚轮 / WGestures 末端组合 / 4 枚对称双键摇杆 /
//!   四边边缘滚轮与滑动 / 中键十字媒体遥控 / 经典右键窗口与标签页方向手势）；
//! - 浏览器专用 `browser`：`R-D -> Ctrl+Shift+T`（严禁覆写 `D-R`，让 22 款主流浏览器自然继承全局 `D-R -> Ctrl+W`）；
//! - 桌面专属 `special_desktop`：**6 条**（`U` 刷新桌面、`D-R` 屏幕截图、`L` 此电脑、`R` 全局秒搜、`D` 显示桌面、默认关闭的 `LDBL` 切换桌面图标；**不禁用右键**）；
//! - 任务栏专属 `special_taskbar`：**5 条**（`L`/`R` 虚拟桌面、`U` 任务视图、`D` 显示桌面、默认关闭的 `LDBL` 显示桌面 + `right: disabled` 保护 Win11 XAML 任务栏原生右键）；
//! - 平滑升级/回填策略：自动识别早期 Rust 测试版写入的缩水 21 条默认方案并无损补齐至完整的 `v1.7.25` 矩阵，
//!   同时 **100% 保留用户任何手动修改过的自定义规则**！

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::action::{ActionType, BuiltinCommand, GestureAction, GestureMapping, KeyStroke};
use crate::constants::{
    DESKTOP_SPECIAL_PROFILE_NAME, EMPTY_SPACE_DOUBLE_CLICK_CODE, TASKBAR_SPECIAL_PROFILE_NAME,
};
use crate::input_policy::{
    ROCKER_CODE_LEFT_MIDDLE, ROCKER_CODE_LEFT_RIGHT, ROCKER_CODE_RIGHT_LEFT,
    ROCKER_CODE_RIGHT_MIDDLE,
};
use crate::profile::{GestureProfile, TriggerModeState, migrate_legacy_browser_profile_dr};

/// 专业右键密集软件元数据（与 `main:src/gesture/GestureInputPolicy.h` `kProRightClickAppPresets` 33 项 1:1 对齐）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProRightClickAppPreset {
    pub process_name: &'static str,
    pub display_name: &'static str,
    pub category: &'static str,
}

/// 全部 33 款 CAD / EDA / 3D 专业右键避让软件清单（单一事实源）。
pub const PRO_RIGHT_CLICK_APP_PRESETS: &[ProRightClickAppPreset] = &[
    // 工业机械 CAD / CAE / BIM
    ProRightClickAppPreset { process_name: "acad.exe", display_name: "AutoCAD", category: "cad" },
    ProRightClickAppPreset { process_name: "zwcad.exe", display_name: "ZWCAD", category: "cad" },
    ProRightClickAppPreset { process_name: "gcad.exe", display_name: "GstarCAD", category: "cad" },
    ProRightClickAppPreset { process_name: "caxa*.exe", display_name: "CAXA CAD", category: "cad" },
    ProRightClickAppPreset { process_name: "ugraf.exe", display_name: "Siemens NX (UG)", category: "cad" },
    ProRightClickAppPreset { process_name: "sldworks.exe", display_name: "SolidWorks", category: "cad" },
    ProRightClickAppPreset { process_name: "cnext.exe", display_name: "CATIA", category: "cad" },
    ProRightClickAppPreset { process_name: "xtop.exe", display_name: "Creo / Pro/ENGINEER", category: "cad" },
    ProRightClickAppPreset { process_name: "inventor.exe", display_name: "Autodesk Inventor", category: "cad" },
    ProRightClickAppPreset { process_name: "fusion360.exe", display_name: "Autodesk Fusion", category: "cad" },
    ProRightClickAppPreset { process_name: "rhino.exe", display_name: "Rhinoceros 3D", category: "cad" },
    ProRightClickAppPreset { process_name: "revit.exe", display_name: "Autodesk Revit", category: "cad" },
    ProRightClickAppPreset { process_name: "sketchup.exe", display_name: "SketchUp", category: "cad" },
    ProRightClickAppPreset { process_name: "microstation.exe", display_name: "MicroStation", category: "cad" },
    ProRightClickAppPreset { process_name: "mastercam.exe", display_name: "Mastercam", category: "cad" },
    // EDA 电子电路与 PCB 设计
    ProRightClickAppPreset { process_name: "x2.exe", display_name: "Altium Designer", category: "eda" },
    ProRightClickAppPreset { process_name: "lceda-pro.exe", display_name: "EasyEDA Pro", category: "eda" },
    ProRightClickAppPreset { process_name: "pcbnew.exe", display_name: "KiCad PCB", category: "eda" },
    ProRightClickAppPreset { process_name: "eeschema.exe", display_name: "KiCad Schematic", category: "eda" },
    ProRightClickAppPreset { process_name: "kicad.exe", display_name: "KiCad", category: "eda" },
    ProRightClickAppPreset { process_name: "allegro.exe", display_name: "Cadence Allegro", category: "eda" },
    ProRightClickAppPreset { process_name: "powerpcb.exe", display_name: "PADS Layout", category: "eda" },
    // 3D DCC / 建模 / 雕刻 / 游戏引擎
    ProRightClickAppPreset { process_name: "blender.exe", display_name: "Blender", category: "dcc3d" },
    ProRightClickAppPreset { process_name: "maya.exe", display_name: "Autodesk Maya", category: "dcc3d" },
    ProRightClickAppPreset { process_name: "3dsmax.exe", display_name: "3ds Max", category: "dcc3d" },
    ProRightClickAppPreset { process_name: "cinema 4d.exe", display_name: "Cinema 4D", category: "dcc3d" },
    ProRightClickAppPreset { process_name: "houdini.exe", display_name: "Houdini", category: "dcc3d" },
    ProRightClickAppPreset { process_name: "houdinifx.exe", display_name: "Houdini FX", category: "dcc3d" },
    ProRightClickAppPreset { process_name: "zbrush.exe", display_name: "ZBrush", category: "dcc3d" },
    ProRightClickAppPreset { process_name: "unrealeditor.exe", display_name: "Unreal Engine", category: "dcc3d" },
    ProRightClickAppPreset { process_name: "ue4editor.exe", display_name: "Unreal Engine 4", category: "dcc3d" },
    ProRightClickAppPreset { process_name: "unity.exe", display_name: "Unity Editor", category: "dcc3d" },
    ProRightClickAppPreset { process_name: "adobe substance 3d painter.exe", display_name: "Substance 3D Painter", category: "dcc3d" },
];

/// `v1.7.25` 默认全局 Profile 黄金预置总条数（防回退单测精确校验基线）。
pub const V1725_DEFAULT_GLOBAL_MAPPING_COUNT: usize = 48;
/// `v1.7.25` 浏览器专用 Profile 预置总条数。
pub const V1725_BROWSER_MAPPING_COUNT: usize = 1;
/// `v1.7.25` 桌面专属 Profile 预置总条数。
pub const V1725_DESKTOP_MAPPING_COUNT: usize = 6;
/// `v1.7.25` 任务栏专属 Profile 预置总条数。
pub const V1725_TASKBAR_MAPPING_COUNT: usize = 5;

/// 全部 `v1.7.25` + `Rust Parity` 幂等迁移标记键名（与老配置 `config.json` 1:1 对齐）。
pub const GESTURE_MIGRATION_FLAG_KEYS: &[&str] = &[
    "initialTimeoutV2Migrated",
    "edgeBrightnessPresetV1Migrated",
    "edgeAppVolumePresetV1Migrated",
    "rockerPresetsV1Migrated",
    "taskbarRightClickPassthroughV1Migrated",
    "quickTranslateDefaultV1Migrated",
    "goldenPresetsV170Migrated",
    "browserProfileDRFixV1719Migrated",
    "emptySpaceDoubleClickPresetsV1Migrated",
    "v1725PresetsParityV1Migrated",
];

fn add_keys_mapping(
    profile: &mut GestureProfile,
    code: &str,
    name: &str,
    keys: &str,
    desc: &str,
    enabled: bool,
) {
    let mut action = GestureAction::send_keys(name, keys);
    action.description = desc.to_string();
    profile.add_mapping(GestureMapping {
        id: code.to_string(),
        enabled,
        instant_execute: false,
        silent_toast: false,
        gesture_code: code.to_string(),
        action,
    });
}

fn add_builtin_mapping(
    profile: &mut GestureProfile,
    code: &str,
    name: &str,
    cmd: BuiltinCommand,
    desc: &str,
    enabled: bool,
) {
    let mut action = GestureAction::builtin(name, cmd);
    action.description = desc.to_string();
    profile.add_mapping(GestureMapping {
        id: code.to_string(),
        enabled,
        instant_execute: false,
        silent_toast: false,
        gesture_code: code.to_string(),
        action,
    });
}

/// 1:1 复刻 `v1.7.25` 正式版 `GestureProfile::createDefaultGlobal()` 全套 **48 条**世界级预置方案。
pub fn create_v1725_default_global_profile() -> GestureProfile {
    let mut p = GestureProfile::new("default");

    // 1. 首屏黄金橱窗核心 4 项（方向导航 + 虚拟桌面滚轮）
    add_keys_mapping(&mut p, "L", "后退", "Alt+Left", "网页/浏览器/文件管理器后退", true);
    add_keys_mapping(&mut p, "R", "前进", "Alt+Right", "网页/浏览器/文件管理器前进", true);
    add_builtin_mapping(
        &mut p,
        "WheelUp",
        "上一个虚拟桌面",
        BuiltinCommand::PrevVirtualDesktop,
        "按住右键向上滚动滚轮切换至上一个虚拟桌面",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "WheelDown",
        "下一个虚拟桌面",
        BuiltinCommand::NextVirtualDesktop,
        "按住右键向下滚动滚轮切换至下一个虚拟桌面",
        true,
    );

    // 2. WGestures 经典轨迹末端组合头牌 (4 项)
    add_builtin_mapping(
        &mut p,
        "U+WheelUp",
        "调高系统音量",
        BuiltinCommand::VolumeUp,
        "按住右键向上划出不松手并向上滚动滚轮，连续调高系统音量",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "U+WheelDown",
        "调低系统音量",
        BuiltinCommand::VolumeDown,
        "按住右键向上划出不松手并向下滚动滚轮，连续调低系统音量",
        true,
    );
    add_keys_mapping(
        &mut p,
        "L+LClick",
        "复制",
        "Ctrl+C",
        "按住右键向左划出不松手轻点左键，单手快速复制选中内容",
        true,
    );
    add_keys_mapping(
        &mut p,
        "R+LClick",
        "粘贴",
        "Ctrl+V",
        "按住右键向右划出不松手轻点左键，单手快速粘贴剪贴板内容",
        true,
    );

    // 3. 完整 4 枚对称双键摇杆预置 (4 项)
    add_keys_mapping(
        &mut p,
        ROCKER_CODE_RIGHT_LEFT,
        "后退",
        "Alt+Left",
        "按住右键不松轻点左键快速后退（支持连点）",
        true,
    );
    add_keys_mapping(
        &mut p,
        ROCKER_CODE_LEFT_RIGHT,
        "前进",
        "Alt+Right",
        "按住左键不拖动轻点右键快速前进",
        true,
    );
    add_keys_mapping(
        &mut p,
        ROCKER_CODE_RIGHT_MIDDLE,
        "关闭标签页",
        "Ctrl+W",
        "按住右键不松轻点中键快速关闭当前标签页或文档",
        true,
    );
    add_keys_mapping(
        &mut p,
        ROCKER_CODE_LEFT_MIDDLE,
        "恢复关闭的标签页",
        "Ctrl+Shift+T",
        "按住左键不拖动轻点中键，快速恢复最近关闭的标签页",
        true,
    );

    // 4. 屏幕底边 / 顶边滚轮单手神技 (4 项)
    add_builtin_mapping(
        &mut p,
        "BottomEdge+WheelUp",
        "调高系统音量",
        BuiltinCommand::VolumeUp,
        "光标移至屏幕底边向上滚动滚轮，单手快速调高系统音量",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "BottomEdge+WheelDown",
        "调低系统音量",
        BuiltinCommand::VolumeDown,
        "光标移至屏幕底边向下滚动滚轮，单手快速调低系统音量",
        true,
    );
    add_keys_mapping(
        &mut p,
        "TopEdge+WheelUp",
        "上一个标签页",
        "Ctrl+Shift+Tab",
        "光标移至屏幕顶边向上滚动滚轮，快速切换至上一个标签页",
        true,
    );
    add_keys_mapping(
        &mut p,
        "TopEdge+WheelDown",
        "下一个标签页",
        "Ctrl+Tab",
        "光标移至屏幕顶边向下滚动滚轮，快速切换至下一个标签页",
        true,
    );

    // 5. 中键十字媒体遥控闭环 (4 项)
    add_keys_mapping(
        &mut p,
        "Middle+L",
        "上一曲",
        "MediaPrev",
        "全局多媒体上一曲 (鼠标中键向左滑动)",
        true,
    );
    add_keys_mapping(
        &mut p,
        "Middle+R",
        "下一曲",
        "MediaNext",
        "全局多媒体下一曲 (鼠标中键向右滑动)",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "Middle+U",
        "播放/暂停",
        BuiltinCommand::MediaPlayPause,
        "按住鼠标中键向上滑动，全局控制多媒体播放或暂停",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "Middle+D",
        "系统静音切换",
        BuiltinCommand::VolumeMute,
        "按住鼠标中键向下滑动，全局一键静音或恢复系统音量",
        true,
    );

    // 6. 其余 WGestures 轨迹末端组合预置 (5 项)
    add_builtin_mapping(
        &mut p,
        "U+MClick",
        "系统静音切换",
        BuiltinCommand::VolumeMute,
        "按住右键向上划出不松手轻点中键，一键静音或恢复系统音量",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "U+LClick",
        "回到顶部",
        BuiltinCommand::ScrollToTop,
        "按住右键向上划出不松手轻点左键，跨应用一键回到顶部",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "D+LClick",
        "滚动到底部",
        BuiltinCommand::ScrollToBottom,
        "按住右键向下划出不松手轻点左键，跨应用一键滚动到底部",
        true,
    );
    add_keys_mapping(
        &mut p,
        "R+WheelUp",
        "上一个标签页",
        "Ctrl+Shift+Tab",
        "按住右键向右划出不松手向上滚动滚轮，连续切换至上一个标签页",
        true,
    );
    add_keys_mapping(
        &mut p,
        "R+WheelDown",
        "下一个标签页",
        "Ctrl+Tab",
        "按住右键向右划出不松手向下滚动滚轮，连续切换至下一个标签页",
        true,
    );

    // 7. 经典右键窗口与标签页方向手势 (18 项)
    add_builtin_mapping(
        &mut p,
        "U",
        "最大化/还原",
        BuiltinCommand::MaximizeRestoreWindow,
        "最大化或还原当前窗口",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "D",
        "最小化",
        BuiltinCommand::MinimizeWindow,
        "最小化当前窗口",
        true,
    );
    add_keys_mapping(&mut p, "D-R", "关闭标签页", "Ctrl+W", "关闭当前标签页或文档", true);
    add_keys_mapping(
        &mut p,
        "R-D",
        "恢复关闭的标签页",
        "Ctrl+Shift+T",
        "重新打开最近关闭的标签页 (如 Chrome/Edge 恢复标签)",
        true,
    );
    add_keys_mapping(&mut p, "D-L", "关闭窗口", "Alt+F4", "关闭当前活动窗口或应用程序", true);
    add_keys_mapping(&mut p, "U-R", "下一个标签页", "Ctrl+Tab", "切换到下一个标签页", true);
    add_keys_mapping(&mut p, "U-L", "上一个标签页", "Ctrl+Shift+Tab", "切换到上一个标签页", true);
    add_keys_mapping(&mut p, "L-U-R", "刷新", "F5", "刷新页面", true);
    add_keys_mapping(&mut p, "U-D", "新建标签页", "Ctrl+T", "新建标签页", true);
    add_keys_mapping(&mut p, "L-D", "显示桌面", "Win+D", "一键显示/隐藏桌面", true);
    add_keys_mapping(&mut p, "R-U", "任务视图", "Win+Tab", "打开 Windows 任务视图", true);
    add_builtin_mapping(
        &mut p,
        "D-R-D",
        "屏幕截图",
        BuiltinCommand::TakeScreenshot,
        "唤起 Tools3000 屏幕截图",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "L-R-D",
        "划词翻译",
        BuiltinCommand::QuickTranslate,
        "画 T 形（←→↓）翻译当前选中或剪贴板中的文字",
        true,
    );
    add_keys_mapping(&mut p, "L-U", "剪切", "Ctrl+X", "剪切选中内容", true);
    add_keys_mapping(&mut p, "R-L", "全选", "Ctrl+A", "全选当前内容", true);
    add_keys_mapping(&mut p, "L-R", "撤销", "Ctrl+Z", "撤销上一步操作", true);
    add_keys_mapping(&mut p, "U-D-U", "强制刷新", "Ctrl+F5", "强制刷新忽略缓存", true);
    add_keys_mapping(
        &mut p,
        "D-U-D",
        "任务管理器",
        "Ctrl+Shift+Escape",
        "打开 Windows 任务管理器",
        true,
    );

    // 8. 屏幕左/右边缘亮度与应用独立音量 (5 项)
    add_builtin_mapping(
        &mut p,
        "LeftEdge+WheelUp",
        "调高屏幕亮度",
        BuiltinCommand::BrightnessUp,
        "提高光标所在显示器的硬件亮度",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "LeftEdge+WheelDown",
        "调低屏幕亮度",
        BuiltinCommand::BrightnessDown,
        "降低光标所在显示器的硬件亮度",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "RightEdge+WheelUp",
        "调高当前应用音量",
        BuiltinCommand::AppVolumeUp,
        "在屏幕右边缘向上滚动滚轮，独立调高当前应用音量",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "RightEdge+WheelDown",
        "调低当前应用音量",
        BuiltinCommand::AppVolumeDown,
        "在屏幕右边缘向下滚动滚轮，独立调低当前应用音量",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "RightEdge+L",
        "静音当前应用",
        BuiltinCommand::AppVolumeMute,
        "在屏幕右边缘向左滑动，一键静音或恢复当前应用音量",
        true,
    );

    debug_assert_eq!(p.mappings.len(), V1725_DEFAULT_GLOBAL_MAPPING_COUNT);
    p
}

/// 1:1 复刻 `v1.7.25` 正式版 `GestureProfile::createBrowserProfile()`（保留 `R-D`，不覆写 `D-R` 遵守 Issue #481）。
pub fn create_v1725_browser_profile() -> GestureProfile {
    let mut p = GestureProfile::new("browser");
    add_keys_mapping(
        &mut p,
        "R-D",
        "恢复关闭的标签页",
        "Ctrl+Shift+T",
        "恢复最近关闭的标签页 (浏览器专用)",
        true,
    );
    debug_assert_eq!(p.mappings.len(), V1725_BROWSER_MAPPING_COUNT);
    p
}

/// 1:1 复刻 `v1.7.25` 正式版 `GestureProfile::createDesktopProfile()`（6 项高频桌面手势，不禁用右键）。
pub fn create_v1725_desktop_profile() -> GestureProfile {
    let mut p = GestureProfile::new(DESKTOP_SPECIAL_PROFILE_NAME);
    add_keys_mapping(&mut p, "U", "刷新桌面", "F5", "刷新桌面图标与排列", true);
    add_builtin_mapping(
        &mut p,
        "D-R",
        "屏幕截图",
        BuiltinCommand::TakeScreenshot,
        "唤起 Tools3000 屏幕截图",
        true,
    );
    add_keys_mapping(&mut p, "L", "打开此电脑", "Win+E", "快速打开 Windows 资源管理器", true);
    add_builtin_mapping(
        &mut p,
        "R",
        "全局秒搜",
        BuiltinCommand::ToggleSearch,
        "呼出 Tools3000 文件与内容搜索",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "D",
        "显示桌面",
        BuiltinCommand::ShowDesktop,
        "一键最小化所有窗口显示桌面",
        true,
    );
    add_builtin_mapping(
        &mut p,
        EMPTY_SPACE_DOUBLE_CLICK_CODE,
        "切换桌面图标",
        BuiltinCommand::ToggleDesktopIcons,
        "在 Windows 桌面空白处左键双击，一键隐藏或显示桌面图标",
        false,
    );
    debug_assert_eq!(p.mappings.len(), V1725_DESKTOP_MAPPING_COUNT);
    p
}

/// 1:1 复刻 `v1.7.25` 正式版 `GestureProfile::createTaskbarProfile()`（5 项 + `right: disabled`）。
pub fn create_v1725_taskbar_profile() -> GestureProfile {
    let mut p = GestureProfile::new(TASKBAR_SPECIAL_PROFILE_NAME);
    p.set_trigger_state("right", TriggerModeState::Disabled);
    add_builtin_mapping(
        &mut p,
        "L",
        "上一个虚拟桌面",
        BuiltinCommand::PrevVirtualDesktop,
        "向左滑动切换至上一个虚拟桌面",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "R",
        "下一个虚拟桌面",
        BuiltinCommand::NextVirtualDesktop,
        "向右滑动切换至下一个虚拟桌面",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "U",
        "任务视图",
        BuiltinCommand::TaskView,
        "呼出 Windows 任务视图 / 时间线",
        true,
    );
    add_builtin_mapping(
        &mut p,
        "D",
        "显示桌面",
        BuiltinCommand::ShowDesktop,
        "快速显示桌面或还原",
        true,
    );
    add_builtin_mapping(
        &mut p,
        EMPTY_SPACE_DOUBLE_CLICK_CODE,
        "双击空白处显示桌面",
        BuiltinCommand::ShowDesktop,
        "在 Windows 任务栏空白处左键双击，一键最小化或还原全部窗口",
        false,
    );
    debug_assert_eq!(p.mappings.len(), V1725_TASKBAR_MAPPING_COUNT);
    p
}

/// 创建全套 4 组 `v1.7.25` 正式版默认 Profiles。
pub fn create_v1725_default_profiles_map() -> HashMap<String, GestureProfile> {
    let mut map = HashMap::with_capacity(4);
    map.insert("default".to_string(), create_v1725_default_global_profile());
    map.insert("browser".to_string(), create_v1725_browser_profile());
    map.insert(
        DESKTOP_SPECIAL_PROFILE_NAME.to_string(),
        create_v1725_desktop_profile(),
    );
    map.insert(
        TASKBAR_SPECIAL_PROFILE_NAME.to_string(),
        create_v1725_taskbar_profile(),
    );
    map
}

/// 按名称创建单组 `v1.7.25` 出厂默认 Profile（未知名称返回 `None`）。
pub fn create_v1725_factory_profile_by_name(name: &str) -> Option<GestureProfile> {
    match name.trim() {
        "default" | "global" => Some(create_v1725_default_global_profile()),
        "browser" => Some(create_v1725_browser_profile()),
        DESKTOP_SPECIAL_PROFILE_NAME => Some(create_v1725_desktop_profile()),
        TASKBAR_SPECIAL_PROFILE_NAME => Some(create_v1725_taskbar_profile()),
        _ => None,
    }
}

/// 配置迁移结果摘要（用于通知上层是否需回写持久化配置）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresetMigrationOutcome {
    pub profiles_mutated: bool,
    pub flags_mutated: bool,
    pub upgraded_from_rust_preview: bool,
    pub injected_count: usize,
}

fn read_bool_flag(obj: &serde_json::Map<String, Value>, key: &str) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// 判断给定 `default` Profile 映射是否严格命中早期 Rust 缩水测试版的出厂默认指纹（不含用户修改）。
fn is_stripped_rust_preview_default_mapping(m: &GestureMapping) -> bool {
    let code = m.gesture_code.to_ascii_uppercase();
    let act = &m.action;
    let desc_empty = act.description.trim().is_empty();
    if !desc_empty {
        return false;
    }
    match code.as_str() {
        "L" | "RBUTTON+LCLICK" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::NavigateBack
                && act.name == "后退"
        }
        "R" | "LBUTTON+RCLICK" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::NavigateForward
                && act.name == "前进"
        }
        "U" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::ScrollToTop
                && act.name == "回到顶部"
        }
        "D" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::ScrollToBottom
                && act.name == "滚动到底部"
        }
        "D-R" | "RBUTTON+MCLICK" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::CloseTab
                && act.name == "关闭标签页"
        }
        "D-L" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::ReopenClosedTab
                && act.name == "恢复关闭标签页"
        }
        "U-L" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::MaximizeRestoreWindow
                && act.name == "最大化/还原窗口"
        }
        "U-R" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::MinimizeWindow
                && act.name == "最小化窗口"
        }
        "WHEELUP" => {
            act.action_type == ActionType::SendKeys
                && act.key_stroke == KeyStroke::parse_str("Ctrl+Shift+Tab")
                && act.name == "上一个标签页"
        }
        "WHEELDOWN" => {
            act.action_type == ActionType::SendKeys
                && act.key_stroke == KeyStroke::parse_str("Ctrl+Tab")
                && act.name == "下一个标签页"
        }
        "TOPEDGE+WHEELUP" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::VolumeUp
                && act.name == "音量加"
        }
        "TOPEDGE+WHEELDOWN" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::VolumeDown
                && act.name == "音量减"
        }
        "BOTTOMEDGE+WHEELUP" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::PrevVirtualDesktop
                && act.name == "上一个虚拟桌面"
        }
        "BOTTOMEDGE+WHEELDOWN" => {
            act.action_type == ActionType::BuiltinCommand
                && act.builtin_cmd == BuiltinCommand::NextVirtualDesktop
                && act.name == "下一个虚拟桌面"
        }
        _ => false,
    }
}

/// 检测 `default` Profile 是否来源于早期 Rust 测试版缩水 21 条出厂配置。
fn looks_like_stripped_rust_preview_default(prof: &GestureProfile) -> bool {
    let preview_hits = prof
        .mappings
        .iter()
        .filter(|m| is_stripped_rust_preview_default_mapping(m))
        .count();
    let has_v1725_signature = prof.has_gesture("L-U-R") || prof.has_gesture("U+WheelUp");
    preview_hits >= 4 && !has_v1725_signature
}

fn inject_missing_presets_into_default(
    profiles: &mut HashMap<String, GestureProfile>,
    fresh_default: &GestureProfile,
    codes: &[&str],
) -> usize {
    let Some(def) = profiles.get_mut("default") else {
        return 0;
    };
    let mut injected = 0usize;
    for &code in codes {
        if !def.has_gesture(code)
            && let Some(mut preset) = fresh_default.find_mapping(code).cloned()
        {
            preset.enabled = true;
            def.add_mapping(preset);
            injected += 1;
        }
    }
    injected
}

/// 幂等补全桌面/任务栏空白处双击预设（仅缺失时追加默认关闭的 `LDBL`，绝不覆盖用户设置）。
fn migrate_empty_space_double_click_presets(profiles: &mut HashMap<String, GestureProfile>) -> bool {
    let mut changed = false;
    let fresh_desk = create_v1725_desktop_profile();
    let fresh_tb = create_v1725_taskbar_profile();
    if let Some(desk) = profiles.get_mut(DESKTOP_SPECIAL_PROFILE_NAME)
        && !desk.has_gesture(EMPTY_SPACE_DOUBLE_CLICK_CODE)
        && let Some(preset) = fresh_desk.find_mapping(EMPTY_SPACE_DOUBLE_CLICK_CODE).cloned()
    {
        desk.add_mapping(preset);
        changed = true;
    }
    if let Some(tb) = profiles.get_mut(TASKBAR_SPECIAL_PROFILE_NAME)
        && !tb.has_gesture(EMPTY_SPACE_DOUBLE_CLICK_CODE)
        && let Some(preset) = fresh_tb.find_mapping(EMPTY_SPACE_DOUBLE_CLICK_CODE).cloned()
    {
        tb.add_mapping(preset);
        changed = true;
    }
    changed
}

/// 对加载后的 Profiles 执行 `v1.7.25` 全部 8 项幂等迁移 + 早期 Rust 缩水测试版无损升级补全。
///
/// 铁律：绝不覆盖用户手动修改过的自定义手势规则！
pub fn migrate_and_backfill_profiles_from_config(
    profiles: &mut HashMap<String, GestureProfile>,
    gesture_obj: &serde_json::Map<String, Value>,
    had_saved_profiles: bool,
) -> PresetMigrationOutcome {
    let mut outcome = PresetMigrationOutcome::default();
    let fresh_default = create_v1725_default_global_profile();

    // 1. 升级早期 Rust 缩水测试版（仅当用户未改动出厂错项时原地替换为 v1.7.25 正版项，并补全缺失预置）
    if !read_bool_flag(gesture_obj, "v1725PresetsParityV1Migrated") {
        outcome.flags_mutated = true;
        if had_saved_profiles {
            if let Some(def) = profiles.get_mut("default")
                && looks_like_stripped_rust_preview_default(def)
            {
                outcome.upgraded_from_rust_preview = true;
                for m in &mut def.mappings {
                    if is_stripped_rust_preview_default_mapping(m)
                        && let Some(canonical) = fresh_default.find_mapping(&m.gesture_code)
                    {
                        let keep_enabled = m.enabled;
                        *m = canonical.clone();
                        m.enabled = keep_enabled;
                        outcome.profiles_mutated = true;
                    }
                }
                for canonical in &fresh_default.mappings {
                    if !def.has_gesture(&canonical.gesture_code) {
                        def.add_mapping(canonical.clone());
                        outcome.injected_count += 1;
                        outcome.profiles_mutated = true;
                    }
                }
                let canonical_order: Vec<String> = fresh_default
                    .mappings
                    .iter()
                    .map(|m| m.gesture_code.clone())
                    .collect();
                def.reorder_mappings(&canonical_order);
            }

            // 浏览器缩水测试版 (`U-D -> Ctrl+R`) 迁移补全 `R-D -> Ctrl+Shift+T`
            if let Some(browser) = profiles.get_mut("browser") {
                let is_stripped_browser = browser.mappings.len() == 1
                    && browser.find_mapping("U-D").is_some_and(|m| {
                        m.action.action_type == ActionType::SendKeys
                            && m.action.key_stroke == KeyStroke::parse_str("Ctrl+R")
                            && m.action.name == "刷新页面"
                            && m.action.description.trim().is_empty()
                    });
                if is_stripped_browser {
                    *browser = create_v1725_browser_profile();
                    outcome.upgraded_from_rust_preview = true;
                    outcome.profiles_mutated = true;
                }
            }

            // 桌面缩水测试版（仅 1 条 `LDBL -> ToggleSearch` + 误禁用 `right`）无损恢复 6 条桌面预置
            if let Some(desk) = profiles.get_mut(DESKTOP_SPECIAL_PROFILE_NAME) {
                let is_stripped_desktop = desk.mappings.len() == 1
                    && desk.find_mapping(EMPTY_SPACE_DOUBLE_CLICK_CODE).is_some_and(|m| {
                        m.action.action_type == ActionType::BuiltinCommand
                            && m.action.builtin_cmd == BuiltinCommand::ToggleSearch
                            && m.action.name == "呼出搜索"
                    });
                if is_stripped_desktop {
                    *desk = create_v1725_desktop_profile();
                    outcome.upgraded_from_rust_preview = true;
                    outcome.profiles_mutated = true;
                }
            }

            // 任务栏缩水测试版（仅 1 条 `LDBL -> OpenTaskManager`）无损恢复 5 条任务栏预置
            if let Some(tb) = profiles.get_mut(TASKBAR_SPECIAL_PROFILE_NAME) {
                let is_stripped_taskbar = tb.mappings.len() == 1
                    && tb.find_mapping(EMPTY_SPACE_DOUBLE_CLICK_CODE).is_some_and(|m| {
                        m.action.action_type == ActionType::BuiltinCommand
                            && m.action.builtin_cmd == BuiltinCommand::OpenTaskManager
                            && m.action.name == "任务管理器"
                    });
                if is_stripped_taskbar {
                    *tb = create_v1725_taskbar_profile();
                    outcome.upgraded_from_rust_preview = true;
                    outcome.profiles_mutated = true;
                }
            }
        }
    }

    // 2. 1:1 复刻 v1.7.25 `GestureEngine::loadFromConfig()` 全部 8 项幂等补全迁移
    if !read_bool_flag(gesture_obj, "edgeBrightnessPresetV1Migrated") {
        outcome.flags_mutated = true;
        let n = inject_missing_presets_into_default(
            profiles,
            &fresh_default,
            &["LeftEdge+WheelUp", "LeftEdge+WheelDown"],
        );
        outcome.injected_count += n;
        if n > 0 {
            outcome.profiles_mutated = true;
        }
    }
    if !read_bool_flag(gesture_obj, "edgeAppVolumePresetV1Migrated") {
        outcome.flags_mutated = true;
        let n = inject_missing_presets_into_default(
            profiles,
            &fresh_default,
            &["RightEdge+WheelUp", "RightEdge+WheelDown", "RightEdge+L"],
        );
        outcome.injected_count += n;
        if n > 0 {
            outcome.profiles_mutated = true;
        }
    }
    if !read_bool_flag(gesture_obj, "rockerPresetsV1Migrated") {
        outcome.flags_mutated = true;
        let n = inject_missing_presets_into_default(
            profiles,
            &fresh_default,
            &[
                ROCKER_CODE_RIGHT_LEFT,
                ROCKER_CODE_LEFT_RIGHT,
                ROCKER_CODE_RIGHT_MIDDLE,
            ],
        );
        outcome.injected_count += n;
        if n > 0 {
            outcome.profiles_mutated = true;
        }
    }
    if !read_bool_flag(gesture_obj, "taskbarRightClickPassthroughV1Migrated") {
        outcome.flags_mutated = true;
        if let Some(tb) = profiles.get_mut(TASKBAR_SPECIAL_PROFILE_NAME)
            && tb.get_trigger_state("right") == TriggerModeState::Default
        {
            tb.set_trigger_state("right", TriggerModeState::Disabled);
            outcome.profiles_mutated = true;
        }
    }
    if !read_bool_flag(gesture_obj, "quickTranslateDefaultV1Migrated") {
        outcome.flags_mutated = true;
        let n = inject_missing_presets_into_default(profiles, &fresh_default, &["L-R-D"]);
        outcome.injected_count += n;
        if n > 0 {
            outcome.profiles_mutated = true;
        }
    }
    if !read_bool_flag(gesture_obj, "goldenPresetsV170Migrated") {
        outcome.flags_mutated = true;
        let n = inject_missing_presets_into_default(
            profiles,
            &fresh_default,
            &[
                "U+WheelUp",
                "U+WheelDown",
                "U+MClick",
                "L+LClick",
                "R+LClick",
                "U+LClick",
                "D+LClick",
                "R+WheelUp",
                "R+WheelDown",
                ROCKER_CODE_LEFT_MIDDLE,
                "BottomEdge+WheelUp",
                "BottomEdge+WheelDown",
                "TopEdge+WheelUp",
                "TopEdge+WheelDown",
                "Middle+U",
                "Middle+D",
            ],
        );
        outcome.injected_count += n;
        if n > 0 {
            if had_saved_profiles
                && let Some(def) = profiles.get_mut("default")
            {
                let top_order: Vec<String> = [
                    "L",
                    "R",
                    "WheelUp",
                    "WheelDown",
                    "U+WheelUp",
                    "U+WheelDown",
                    "L+LClick",
                    "R+LClick",
                    ROCKER_CODE_RIGHT_LEFT,
                    ROCKER_CODE_LEFT_RIGHT,
                    ROCKER_CODE_RIGHT_MIDDLE,
                    ROCKER_CODE_LEFT_MIDDLE,
                    "BottomEdge+WheelUp",
                    "BottomEdge+WheelDown",
                    "TopEdge+WheelUp",
                    "TopEdge+WheelDown",
                    "Middle+L",
                    "Middle+R",
                    "Middle+U",
                    "Middle+D",
                ]
                .into_iter()
                .map(str::to_string)
                .collect();
                def.reorder_mappings(&top_order);
            }
            outcome.profiles_mutated = true;
        }
    }
    if !read_bool_flag(gesture_obj, "browserProfileDRFixV1719Migrated") {
        outcome.flags_mutated = true;
        if let Some(browser) = profiles.get_mut("browser")
            && migrate_legacy_browser_profile_dr(browser)
        {
            outcome.profiles_mutated = true;
        }
    }
    if !read_bool_flag(gesture_obj, "emptySpaceDoubleClickPresetsV1Migrated") {
        outcome.flags_mutated = true;
        if migrate_empty_space_double_click_presets(profiles) {
            outcome.profiles_mutated = true;
        }
    }

    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn v1725_default_profiles_match_exact_counts_and_every_key_mapping() {
        let global = create_v1725_default_global_profile();
        assert_eq!(global.mappings.len(), 48);

        // 核对全部 48 条预置编码与关键动作 0 遗漏
        let expected_send_keys: &[(&str, &str)] = &[
            ("L", "Alt+Left"),
            ("R", "Alt+Right"),
            ("L+LClick", "Ctrl+C"),
            ("R+LClick", "Ctrl+V"),
            ("RButton+LClick", "Alt+Left"),
            ("LButton+RClick", "Alt+Right"),
            ("RButton+MClick", "Ctrl+W"),
            ("LButton+MClick", "Ctrl+Shift+T"),
            ("TopEdge+WheelUp", "Ctrl+Shift+Tab"),
            ("TopEdge+WheelDown", "Ctrl+Tab"),
            ("Middle+L", "MediaPrev"),
            ("Middle+R", "MediaNext"),
            ("R+WheelUp", "Ctrl+Shift+Tab"),
            ("R+WheelDown", "Ctrl+Tab"),
            ("D-R", "Ctrl+W"),
            ("R-D", "Ctrl+Shift+T"),
            ("D-L", "Alt+F4"),
            ("U-R", "Ctrl+Tab"),
            ("U-L", "Ctrl+Shift+Tab"),
            ("L-U-R", "F5"),
            ("U-D", "Ctrl+T"),
            ("L-D", "Win+D"),
            ("R-U", "Win+Tab"),
            ("L-U", "Ctrl+X"),
            ("R-L", "Ctrl+A"),
            ("L-R", "Ctrl+Z"),
            ("U-D-U", "Ctrl+F5"),
            ("D-U-D", "Ctrl+Shift+Escape"),
        ];
        for &(code, keys) in expected_send_keys {
            let m = global
                .find_mapping(code)
                .unwrap_or_else(|| panic!("missing global preset {code}"));
            assert!(m.enabled, "{code} must be enabled by default");
            assert_eq!(m.action.action_type, ActionType::SendKeys, "{code} must be SendKeys");
            let expected_ks = KeyStroke::parse_str(keys);
            assert_ne!(expected_ks.virtual_key, 0, "KeyStroke {keys} parsed to 0!");
            assert_eq!(
                m.action.key_stroke, expected_ks,
                "preset {code} expected {keys}"
            );
        }

        let expected_builtins: &[(&str, BuiltinCommand)] = &[
            ("WheelUp", BuiltinCommand::PrevVirtualDesktop),
            ("WheelDown", BuiltinCommand::NextVirtualDesktop),
            ("U+WheelUp", BuiltinCommand::VolumeUp),
            ("U+WheelDown", BuiltinCommand::VolumeDown),
            ("BottomEdge+WheelUp", BuiltinCommand::VolumeUp),
            ("BottomEdge+WheelDown", BuiltinCommand::VolumeDown),
            ("Middle+U", BuiltinCommand::MediaPlayPause),
            ("Middle+D", BuiltinCommand::VolumeMute),
            ("U+MClick", BuiltinCommand::VolumeMute),
            ("U+LClick", BuiltinCommand::ScrollToTop),
            ("D+LClick", BuiltinCommand::ScrollToBottom),
            ("U", BuiltinCommand::MaximizeRestoreWindow),
            ("D", BuiltinCommand::MinimizeWindow),
            ("D-R-D", BuiltinCommand::TakeScreenshot),
            ("L-R-D", BuiltinCommand::QuickTranslate),
            ("LeftEdge+WheelUp", BuiltinCommand::BrightnessUp),
            ("LeftEdge+WheelDown", BuiltinCommand::BrightnessDown),
            ("RightEdge+WheelUp", BuiltinCommand::AppVolumeUp),
            ("RightEdge+WheelDown", BuiltinCommand::AppVolumeDown),
            ("RightEdge+L", BuiltinCommand::AppVolumeMute),
        ];
        for &(code, cmd) in expected_builtins {
            let m = global
                .find_mapping(code)
                .unwrap_or_else(|| panic!("missing global builtin preset {code}"));
            assert!(m.enabled);
            assert_eq!(m.action.action_type, ActionType::BuiltinCommand);
            assert_eq!(m.action.builtin_cmd, cmd, "preset {code} mismatch");
            assert!(
                cmd.to_actions_bus_code().is_some(),
                "builtin preset {code} ({cmd:?}) must map to valid actions bus code"
            );
        }
        assert_eq!(expected_send_keys.len() + expected_builtins.len(), 48);

        let browser = create_v1725_browser_profile();
        assert_eq!(browser.mappings.len(), 1);
        assert!(browser.find_mapping("R-D").is_some());
        assert!(browser.find_mapping("D-R").is_none());

        let desktop = create_v1725_desktop_profile();
        assert_eq!(desktop.mappings.len(), 6);
        assert_eq!(desktop.get_trigger_state("right"), TriggerModeState::Default);
        assert!(!desktop.find_mapping(EMPTY_SPACE_DOUBLE_CLICK_CODE).unwrap().enabled);

        let taskbar = create_v1725_taskbar_profile();
        assert_eq!(taskbar.mappings.len(), 5);
        assert_eq!(taskbar.get_trigger_state("right"), TriggerModeState::Disabled);
        assert!(!taskbar.find_mapping(EMPTY_SPACE_DOUBLE_CLICK_CODE).unwrap().enabled);

        assert_eq!(PRO_RIGHT_CLICK_APP_PRESETS.len(), 33);
    }

    #[test]
    fn stripped_rust_preview_config_upgrades_to_v1725_without_clobbering_user_edits() {
        // 构造早期 Rust 测试版缩水配置，其中用户手动把 `L` 改成了自定义快捷键 `Ctrl+Shift+B`
        let mut def = GestureProfile::new("default");
        def.add_mapping(GestureMapping {
            id: "L".to_string(),
            enabled: true,
            instant_execute: false,
            silent_toast: false,
            gesture_code: "L".to_string(),
            action: GestureAction::send_keys("我的自定义书签", "Ctrl+Shift+B"),
        });
        for (code, name, cmd) in [
            ("R", "前进", BuiltinCommand::NavigateForward),
            ("U", "回到顶部", BuiltinCommand::ScrollToTop),
            ("D", "滚动到底部", BuiltinCommand::ScrollToBottom),
            ("D-R", "关闭标签页", BuiltinCommand::CloseTab),
            ("D-L", "恢复关闭标签页", BuiltinCommand::ReopenClosedTab),
        ] {
            def.add_mapping(GestureMapping {
                id: code.to_string(),
                enabled: true,
                instant_execute: false,
                silent_toast: false,
                gesture_code: code.to_string(),
                action: GestureAction::builtin(name, cmd),
            });
        }
        let mut profiles = HashMap::new();
        profiles.insert("default".to_string(), def);
        let obj = json!({}).as_object().unwrap().clone();

        let out = migrate_and_backfill_profiles_from_config(&mut profiles, &obj, true);
        assert!(out.upgraded_from_rust_preview);
        assert!(out.profiles_mutated);

        let upgraded = profiles.get("default").unwrap();
        assert_eq!(upgraded.mappings.len(), 48);
        // 用户自定义的 L 必须原样保留，绝不覆写！
        let custom_l = upgraded.find_mapping("L").unwrap();
        assert_eq!(custom_l.action.name, "我的自定义书签");
        assert_eq!(custom_l.action.key_stroke, KeyStroke::parse_str("Ctrl+Shift+B"));
        // 未改动过的 D-L / R / D-R 应升级回 v1.7.25 标准动作，且 L-U-R 等 42 条缺失预置完整补回！
        assert_eq!(upgraded.find_mapping("D-L").unwrap().action.key_stroke, KeyStroke::parse_str("Alt+F4"));
        assert_eq!(upgraded.find_mapping("R").unwrap().action.key_stroke, KeyStroke::parse_str("Alt+Right"));
        assert_eq!(upgraded.find_mapping("L-U-R").unwrap().action.key_stroke, KeyStroke::parse_str("F5"));
    }
}
