#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// WindowContextResolver.h — 跨模块窗口上下文工作路径提取与命令行安全启动器
//
// 驻留 Tools3000Core.dll（TOOLS3000CORE_API 导出），供鼠标手势 ShellCommand、
// 触发角及快捷自动化能力共用，严格遵循 SRP / 最小权限降权原则。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_WINDOWCONTEXTRESOLVER_H
#define TOOLS3000_CORE_UTILS_WINDOWCONTEXTRESOLVER_H

#include "core/utils/Export.h"

#include <windows.h>

#include <string>
#include <string_view>

namespace tools3000::core {

/// 从目标窗口解析出的执行上下文信息（全字段均为 UTF-8）
struct WindowContextInfo {
    std::string workingDir;    // 最精准的本地工作目录（已校验存在，保底用户主目录）
    std::string selectedFile;  // 若目标窗口为资源管理器/桌面且存在选中文件，则填充其完整路径
    std::string windowTitle;   // 目标窗口标题
    std::string processName;   // 目标窗口进程文件名（如 explorer.exe / Code.exe）
    bool isFileManager = false;
};

/// 纯函数：从路径栏/标题栏原始文本中提取本地盘符或 UNC 目录候选（清洗 Bidi 控制符、Total Commander *.* 尾缀等）
TOOLS3000CORE_API std::wstring extractDirectoryCandidateFromText(std::wstring_view rawText);

/// 提取并校验已存在的本地目录路径（若文本中指向文件则自动回落至父目录）
TOOLS3000CORE_API std::wstring extractExistingDirectoryFromText(std::wstring_view rawText);

/// 解析指定窗口句柄的完整上下文工作目录与元数据（可在后台线程安全调用，内部管理 STA COM）
TOOLS3000CORE_API WindowContextInfo resolveWindowContext(HWND targetHwnd);

/// 精准读取 OneCommander 主窗口暴露的官方 UIA AutomationId("CurrentPathGet") 当前激活面板目录（零全树扫描）
TOOLS3000CORE_API std::wstring queryOneCommanderCurrentPathW(HWND oneCommanderRoot);

/// 解析用户主目录 (%USERPROFILE%，UTF-8)
TOOLS3000CORE_API std::string getUserHomeDirectoryUtf8();

/// 读取当前系统剪贴板纯文本快照（有界截断，避免超大剪贴板阻塞命令行变量展开）
TOOLS3000CORE_API std::string readClipboardPlainTextSnapshot(size_t maxChars = 4096);

/// 探测外部命令行程序是否在 PATH 或系统标准目录存在（如 wt.exe / pwsh.exe）
TOOLS3000CORE_API std::wstring findCommandExecutableOnSystem(std::wstring_view exeName);

/// 安全启动命令行进程：
///   - runAsAdmin == false: 强制采用中等完整性降权启动（可见终端经桌面 Explorer COM；
///     静默无窗经桌面 Explorer 降权令牌 + CreateProcessWithTokenW + CREATE_NO_WINDOW），
///     绝不意外泄露管理员令牌；
///   - runAsAdmin == true:  显式提权执行（当前已提权且无窗直接 CreateProcessW，否则走 runas）。
TOOLS3000CORE_API bool launchShellCommand(
    const std::wstring& exePath,
    const std::wstring& args,
    const std::wstring& workingDir,
    bool hiddenWindow,
    bool runAsAdmin);

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_WINDOWCONTEXTRESOLVER_H
