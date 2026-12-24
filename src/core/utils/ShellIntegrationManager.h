#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ShellIntegrationManager.h — Tools3000 全域统一 Windows 资源管理器右键菜单集成中枢
//
// 架构特性:
//   1. 纯 HKCU、0 管理员提权、0 DLL 注入、0 COM 外壳扩展常驻
//   2. 单一事实源 (SSOT) 收编全部 7 项右键菜单动作（全部默认关闭）:
//      - SearchFolder      (/search/contextMenuFolderSearch)
//      - PinImage          (/capture/contextMenuPinImage)
//      - OcrImage          (/ocr/contextMenuOcrImage)
//      - PicasaViewer      (/picasa/contextMenuOpenImage)
//      - QuickLookPreview  (/quickLook/contextMenuPreview)
//      - DialogAddFavorite (/dialog/contextMenuAddFavorite)
//      - FileLocksmith     (/fileLocksmith/contextMenuEnabled + /fileLocksmith/contextMenuShiftOnly)
//   3. 智能自动折叠级联菜单引擎 (planShellMenusForScope):
//      - 单作用域 0 项普通动作 -> 零注册表残留
//      - 单作用域 1 项普通动作 -> 直接一级平铺（带品牌名，零多余二级菜单）
//      - 单作用域 >=2 项普通动作 -> 自动折叠进静态 HKCU Tools3000 > 级联子菜单（简洁动作名）
//      - Shift-only (Extended) 动作独立平铺，绝不干扰普通右键菜单折叠判定
//   4. 路径归一化 (normalizeShellTargetPath) 与受控 CLI 单实例转发文件信标
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_SHELLINTEGRATIONMANAGER_H
#define TOOLS3000_CORE_UTILS_SHELLINTEGRATIONMANAGER_H

#include "core/utils/Export.h"

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::core {

/// 全仓受管的 7 项 Windows 资源管理器右键菜单动作枚举（全部默认关闭）
enum class ShellContextAction : uint8_t {
    SearchFolder = 0,
    PinImage = 1,
    OcrImage = 2,
    PicasaViewer = 3,
    QuickLookPreview = 4,
    DialogAddFavorite = 5,
    FileLocksmith = 6,
};

/// 5 个 Windows 资源管理器右键注册表作用域（相对 HKCU\Software\Classes）
enum class ShellMenuScope : uint8_t {
    AllFiles = 0,            ///< *\shell
    ImageFile = 1,           ///< SystemFileAssociations\image\shell
    Directory = 2,           ///< Directory\shell
    DirectoryBackground = 3, ///< Directory\Background\shell
    Drive = 4,               ///< Drive\shell
};

/// 全部 7 项右键菜单动作的开关快照（默认全关，仅 FileLocksmith Shift-only 默认开启）
struct ShellContextConfig {
    bool searchFolder = false;
    bool pinImage = false;
    bool ocrImage = false;
    bool fileLocksmith = false;
    bool fileLocksmithShiftOnly = true;
    bool picasaViewer = false;
    bool quickLookPreview = false;
    bool dialogAddFavorite = false;
};

/// 单个经规划器生成的注册表菜单动词描述符
struct ShellPlannedVerb {
    ShellContextAction action = ShellContextAction::SearchFolder;
    std::wstring keyName;      ///< 一级平铺为 "Tools3000.<id>"；级联子项为 "01_<id>"
    std::wstring label;        ///< 本地化 MUIVerb（平铺带品牌，级联用简洁动作名）
    std::wstring icon;         ///< "\"<exePath>\",0"
    std::wstring command;      ///< 完整 command 默认值命令行
    bool extendedShiftOnly = false;
};

/// 单作用域智能自动折叠规划结果（纯数据结构，零副作用）
struct ShellScopeMenuPlan {
    ShellMenuScope scope = ShellMenuScope::AllFiles;
    std::wstring scopeShellRelativePath;      ///< 如 L"Directory\\shell"
    bool collapsedIntoSubmenu = false;        ///< 普通项数 >= 2 时为 true
    std::wstring cascadeParentKeyName;        ///< 折叠时为 L"Tools3000.Menu"
    std::wstring cascadeParentLabel;          ///< 折叠时为 L"Tools3000"
    std::wstring cascadeParentIcon;           ///< 折叠时为 "\"<exePath>\",0"
    std::vector<ShellPlannedVerb> topLevelVerbs; ///< 一级平铺项（单普通项和/或独立 Shift-only 项）
    std::vector<ShellPlannedVerb> cascadeVerbs;  ///< 折叠进 Tools3000.Menu\shell\<keyName> 的子项
};

class TOOLS3000CORE_API ShellIntegrationManager {
public:
    static constexpr const wchar_t* kDefaultRegRootPrefix = L"Software\\Classes";
    static constexpr const wchar_t* kCascadeMenuKeyName = L"Tools3000.Menu";
    static constexpr const wchar_t* kLegacyPinImageKeyName = L"Tools3000PinImage";

    /// 返回动作对应的 ConfigManager JSON Pointer 路径
    static const char* configKeyForAction(ShellContextAction action) noexcept;

    /// 返回动作对应的稳定注册表动词 ID（如 L"SearchFolder"、L"PinImage"）
    static const wchar_t* verbIdForAction(ShellContextAction action) noexcept;

    /// 返回作用域对应的相对 shell 注册表子路径（如 L"Directory\\shell"）
    static const wchar_t* scopeShellRelativePath(ShellMenuScope scope) noexcept;

    /// 从 ConfigManager 读取全部 7 项右键动作配置快照（兼容 FileLocksmith 历史配置键迁移）
    static ShellContextConfig readConfigState();

    /// 查询指定右键动作是否在配置中启用
    static bool isActionEnabled(ShellContextAction action);

    /// 查询 FileLocksmith 右键动作是否配置为仅 Shift+右键 (Extended)
    static bool isFileLocksmithShiftOnly();

    /// 更新指定右键动作配置并触发全量幂等 HKCU 注册表同步（含自动折叠/展开）
    static bool setActionEnabled(ShellContextAction action,
                                 bool enabled,
                                 bool shiftOnly = false,
                                 const std::wstring& exePathOverride = {},
                                 const std::wstring& regRootPrefixOverride = {});

    /// 纯规划函数：按作用域与配置快照独立计算平铺或自动折叠进 Tools3000 > 级联子菜单的方案
    static ShellScopeMenuPlan planShellMenusForScope(ShellMenuScope scope,
                                                     const ShellContextConfig& cfg,
                                                     const std::wstring& exePath);

    /// 读取 ConfigManager 当前开关执行全量幂等同步（先清全部受管键，再按规划重写，仅触发一次 SHChangeNotify）
    static bool syncAllFromConfig(const std::wstring& exePathOverride = {},
                                  const std::wstring& regRootPrefixOverride = {});

    /// 按显式配置快照执行全量幂等 HKCU 同步（便于单测与预览校验）
    static bool syncAllForConfig(const ShellContextConfig& cfg,
                                 const std::wstring& exePathOverride = {},
                                 const std::wstring& regRootPrefixOverride = {});

    /// 彻底清理全部受管 HKCU 注册表键（含级联父键、7 项动词键及历史兼容键）
    static bool clearAllManagedMenus(const std::wstring& regRootPrefixOverride = {});

    /// 查询指定动作当前是否已真实注册于 HKCU（同时识别一级平铺、级联子菜单与历史兼容键）
    static bool isActionRegisteredInRegistry(ShellContextAction action,
                                             bool* outShiftOnly = nullptr,
                                             const std::wstring& regRootPrefixOverride = {});

    /// 返回全部受管 HKCU 注册表键相对路径清单（与 installer.iss / 卸载脚本 100% 对齐）
    static std::vector<std::wstring> allManagedRegistryKeyPaths(
        const std::wstring& regRootPrefixOverride = {});

    /// 归一化资源管理器传入路径（彻底修复盘符根 "D:\" 经 CRT 转义变为 D:" 的经典 Bug）
    static std::wstring normalizeShellTargetPath(std::wstring_view rawPath);

    /// 原子写入受控 CLI 单实例转发请求文件（UTF-8 JSON + 硬件刷写）
    static bool writeCliActionRequest(const std::wstring& fileName,
                                      const std::string& action,
                                      const std::wstring& targetPath,
                                      const std::wstring& overrideDir = {});

    /// 读取并消费（即读即删）受控 CLI 单实例转发请求文件
    static std::optional<std::pair<std::string, std::wstring>> consumeCliActionRequest(
        const std::wstring& fileName,
        const std::wstring& overrideDir = {});
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_SHELLINTEGRATIONMANAGER_H
