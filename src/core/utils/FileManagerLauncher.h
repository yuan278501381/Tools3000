#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// FileManagerLauncher.h — 全域统一第三方文件管理器策略引擎 (SSOT)
//
// 职责:
//   1. 解决 Issue #42：当 Arke / Files / OneCommander / Directory Opus /
//      Total Commander / XYplorer / Q-Dir 等第三方文件管理器设为默认（或用户显式指定）时，
//      彻底杜绝因受损 DelegateExecute COM 类或提权 High IL HKCU 隔离引发的
//      「没有注册类 (REGDB_E_CLASSNOTREG)」原生错误弹窗。
//   2. 严格策略分发（Auto 跟随系统默认 / Preset 预设探测 / Custom 自定义命令模板），
//      文件搜索、QuickLook 预览、截图历史、文件锁解锁、工作区全域统一受益。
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

struct FileManagerLaunchPlan {
    bool useNativeShellSelect = true;   // true = 使用原生 SHOpenFolderAndSelectItems + explorer 兜底
    std::wstring exePath;
    std::wstring args;
    std::wstring watchProcessName;      // 传给前置切焦守卫的目标进程名（小写，如 L"arke.exe" / L"explorer.exe"）
    bool expectCabinetFolder = true;    // 仅当目标为原生 explorer.exe 时为 true
    std::string resolvedId = "explorer";
};

class TOOLS3000CORE_API FileManagerLauncher {
public:
    /// 从 ConfigManager 读取当前文件管理器配置
    static FileManagerConfig loadConfig();

    /// 持久化文件管理器配置到 ConfigManager (/general/fileManager/*)
    static bool saveConfig(const FileManagerConfig& cfg);

    /// 返回给前端设置页的标准状态 JSON（含当前配置、系统默认识别结果、已安装列表）
    static nlohmann::json getConfigAndDetectedJson();

    /// 更新前端传入的配置 JSON 并返回最新状态 JSON
    static nlohmann::json updateConfigFromJson(const nlohmann::json& params);

    /// 读取 Windows 注册表 (HKCU/HKCR Folder & Directory) 解析当前系统默认文件管理器可执行文件路径
    /// 返回空字符串或 explorer.exe 表示仍为系统默认资源管理器
    static std::wstring detectSystemDefaultExePath();

    /// 探测本机已安装的主流第三方文件管理器清单（含是否当前系统默认标记）
    static std::vector<DetectedFileManager> detectInstalledManagers();

    /// 从注册表命令模板字符串（如 "\"C:\\Path\\Arke.exe\" \"%1\""）安全提取可执行文件路径（纯静态可单测）
    static std::wstring extractExecutableFromCommandString(const std::wstring& rawCommand);

    /// 按可执行文件 basename 匹配预设 ID（如 L"Arke.exe" -> "arke"，未知则返回空串）
    static std::string matchPresetIdByExePath(const std::wstring& exePath);

    /// 根据配置、系统默认管理器与目标路径求解最终启动计划（纯算法无 I/O，支持 100% 离线单测）
    static FileManagerLaunchPlan resolveLaunchPlan(
        const std::wstring& targetPath,
        bool isDirectory,
        const FileManagerConfig& cfg,
        const std::wstring& systemDefaultExePath,
        const std::vector<DetectedFileManager>& detectedManagers);

    /// 格式化命令模板占位符 ({path} / {dir} / {name} / %1)
    static std::wstring expandCommandTemplate(
        const std::wstring& tmpl,
        const std::wstring& targetPath,
        const std::wstring& dirPath,
        const std::wstring& fileName);

    /// 通过桌面降权通道 / 无 UI ShellExecuteExW / CreateProcessW 执行启动计划（严禁弹出系统错误对话框）
    static bool executePlanSilently(const FileManagerLaunchPlan& plan);
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_FILEMANAGERLAUNCHER_H
