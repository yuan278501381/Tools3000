#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// FileManagerLauncher.h — 全域统一第三方文件管理器策略引擎 (SSOT)
//
// 职责:
//   1. 解决 Issue #42 & #62：当 RustyFiles / Arke / Files / OneCommander /
//      Directory Opus / Total Commander / XYplorer / Q-Dir / FreeCommander 等
//      第三方文件管理器设为系统默认、预设选中或自定义命令时，全域（搜索打开文件夹、
//      搜索定位、QuickLook、截图/录屏、文件锁解锁、设置目录等）统一按策略路由，
//      彻底杜绝绕过自定义管理器或触发「没有注册类 (REGDB_E_CLASSNOTREG)」弹窗。
//   2. 严格区分 OpenDirectory（进入目录内部）与 RevealItem（打开父目录并高亮选中），
//      提供多源自动发现管线（注册表默认/App Paths/Uninstall/标准目录/PATH）与
//      实时生效状态诊断。
//   3. 全链路 ShellExecuteExW 强制 SEE_MASK_FLAG_NO_UI + 桌面 Medium IL 降权启动 +
//      零阻塞多级降级保底，同步输出实际进程名驱动前置切焦守卫。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_FILEMANAGERLAUNCHER_H
#define TOOLS3000_CORE_UTILS_FILEMANAGERLAUNCHER_H

#include "core/utils/Export.h"

#include <nlohmann/json.hpp>

#include <string>
#include <vector>

namespace tools3000::core {

enum class FileManagerAction {
    OpenDirectory = 0,     // 直接打开目标文件夹内部 (openFolderArgs)
    RevealItem = 1,        // 打开目标所在父目录并高亮选中目标 (selectFileArgs; 盘符根自动降级 OpenDirectory)
    OpenOrSelectAuto = 2,  // 兼容语义：目录走 OpenDirectory，普通文件走 RevealItem
};

struct FileManagerConfig {
    std::string mode = "auto";  // "auto" | "preset" | "custom"
    std::string presetId = "explorer";
    std::string customExePath;
    std::string customOpenFolderArgs = "\"{dir}\"";
    std::string customSelectFileArgs = "\"{path}\"";
};

struct DetectedFileManager {
    std::string id;
    std::string name;
    std::string exePath;
    std::string openFolderArgs;
    std::string selectFileArgs;
    bool installed = false;
    bool isSystemDefault = false;
};

struct EffectiveFileManagerInfo {
    std::string configuredMode = "auto";
    std::string resolvedId = "explorer";
    std::string displayName = "Windows Explorer";
    std::string exePath;
    bool valid = true;
    bool fallbackToExplorer = false;
    std::string fallbackReason;  // "" | "custom_exe_empty" | "custom_exe_not_found" | "preset_not_installed"
};

struct FileManagerLaunchPlan {
    bool useNativeShellSelect = true;   // true = 使用原生 SHOpenFolderAndSelectItems + explorer 兜底
    bool revealInParent = false;        // 原生模式下：true = 高亮选中目标；false = 直接打开目标目录
    std::wstring exePath;
    std::wstring args;
    std::wstring watchProcessName;      // 传给前置切焦守卫的目标进程名（小写，如 L"rustyfiles.exe" / L"explorer.exe"）
    bool expectCabinetFolder = true;    // 仅当目标为原生 explorer.exe 时为 true
    std::string resolvedId = "explorer";
};

struct FileManagerTestResult {
    bool success = false;
    std::string path;
    std::string resolvedId = "explorer";
    std::string displayName = "Windows Explorer";
    std::string exePath;
    std::string args;
    std::string errorCode;  // "" | "CUSTOM_EXE_EMPTY" | "CUSTOM_EXE_NOT_FOUND" | "PRESET_NOT_INSTALLED" | "LAUNCH_FAILED"
};

class TOOLS3000CORE_API FileManagerLauncher {
public:
    /// 从 ConfigManager 读取当前文件管理器配置
    static FileManagerConfig loadConfig();

    /// 持久化文件管理器配置到 ConfigManager (/general/fileManager/*)
    static bool saveConfig(const FileManagerConfig& cfg);

    /// 返回给前端设置页的标准状态 JSON（含当前配置、实际生效诊断、系统默认识别结果、已安装列表）
    static nlohmann::json getConfigAndDetectedJson(bool forceRefresh = false);

    /// 更新前端传入的配置 JSON 并返回最新状态 JSON
    static nlohmann::json updateConfigFromJson(const nlohmann::json& params);

    /// 读取 Windows 注册表 (HKCU/HKCR Folder & Directory) 解析当前系统默认文件管理器可执行文件路径
    /// 返回空字符串或 explorer.exe 表示仍为系统默认资源管理器
    static std::wstring detectSystemDefaultExePath();

    /// 探测本机已安装的主流第三方文件管理器清单（支持 App Paths / Uninstall / 标准目录 / Scoop / PATH）
    static std::vector<DetectedFileManager> detectInstalledManagers(bool forceRefresh = false);

    /// 清洗用户输入的可执行文件路径（去空白、去包裹引号、展开环境变量）
    static std::wstring sanitizeExecutablePath(const std::wstring& rawPath);

    /// 规范化目标路径（去包裹引号与非根目录尾随反斜杠，保留盘符根如 E:\ 与 UNC 根）
    static std::wstring normalizeTargetPath(const std::wstring& rawPath);

    /// 从注册表命令模板字符串（如 "\"C:\\Path\\Arke.exe\" \"%1\""）安全提取可执行文件路径（纯静态可单测）
    static std::wstring extractExecutableFromCommandString(const std::wstring& rawCommand);

    /// 按可执行文件 basename 匹配预设 ID（如 L"rustyfiles.exe" -> "rustyfiles"，未知则返回空串）
    static std::string matchPresetIdByExePath(const std::wstring& exePath);

    /// 根据配置、系统默认管理器与探测结果评估当前真实生效的文件管理器与降级原因（可离线单测）
    static EffectiveFileManagerInfo evaluateEffectiveManager(
        const FileManagerConfig& cfg,
        const std::wstring& systemDefaultExePath,
        const std::vector<DetectedFileManager>& detectedManagers,
        bool verifyCustomExeOnDisk = true);

    /// 根据配置、系统默认管理器与目标路径求解最终启动计划（纯算法无 I/O，支持 100% 离线单测）
    static FileManagerLaunchPlan resolveLaunchPlan(
        const std::wstring& targetPath,
        bool isDirectory,
        const FileManagerConfig& cfg,
        const std::wstring& systemDefaultExePath,
        const std::vector<DetectedFileManager>& detectedManagers,
        FileManagerAction action = FileManagerAction::OpenOrSelectAuto);

    /// 格式化命令模板占位符 ({path} / {dir} / {name} / %1)
    static std::wstring expandCommandTemplate(
        const std::wstring& tmpl,
        const std::wstring& targetPath,
        const std::wstring& dirPath,
        const std::wstring& fileName);

    /// 通过桌面降权通道 / 无 UI ShellExecuteExW / CreateProcessW 执行启动计划（严禁弹出系统错误对话框）
    static bool executePlanSilently(const FileManagerLaunchPlan& plan);

    /// 严格按当前配置执行一次测试打开（配置失效时不静默假装成功回退 Explorer，返回结构化诊断）
    static FileManagerTestResult testConfiguredManager(const std::wstring& testDirPath);
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_FILEMANAGERLAUNCHER_H
