#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DirectoryOpusHelper — Directory Opus 12 / 13 官方多标签与双栏源路径探测 (SSOT)
//
// 分层探测策略（零注册表依赖、零空闲开销、严格超时护栏）：
//   1. 官方金标准：从运行中的 dopus.exe 同目录定位 dopusrt.exe，静默有界调用
//      `dopusrt.exe /info <temp.xml>,paths`（带 350ms TTL 缓存与 RAII 临时文件清理），
//      精准识别双栏源窗格 (source) 与全部已打开标签页路径；
//   2. 低延迟回退：统一维护 DOpus 13 (`dopus.pathfield`) 与 DOpus 12
//      (`dopus.lister.pathfield` / `dopus.breadcrumb`) 子控件类名判定单一事实源。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_DIRECTORYOPUSHELPER_H
#define TOOLS3000_CORE_UTILS_DIRECTORYOPUSHELPER_H

#include "core/utils/Export.h"

#include <windows.h>

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core {

struct DirectoryOpusSnapshot {
    bool valid = false;
    /// 与目标 Lister 窗口匹配的活动源标签页路径（若未指定目标则取全局活跃 Lister 源栏）
    std::wstring activeFolderW;
    /// 全部已打开 DOpus Lister / 双栏 / 多标签页的去重有效真实目录列表（按活跃优先级排序）
    std::vector<std::wstring> allOpenFoldersW;
};

/// 判定 Win32 子控件类名是否为 Directory Opus 12/13 地址栏或面包屑控件（大小写无关）
TOOLS3000CORE_API bool isDirectoryOpusPathControlClass(std::wstring_view className) noexcept;

/// 纯逻辑解析 `dopusrt.exe /info <file>,paths` 输出 XML（支持 UTF-8/UTF-16LE BOM 与 XML 实体解码）
TOOLS3000CORE_API DirectoryOpusSnapshot parseDirectoryOpusPathsXml(
    std::string_view rawBytes,
    HWND targetListerHwnd = nullptr);

/// 有界查询指定 DOpus Lister 窗口的活动目录与全部打开标签页（非 DOpus 窗口 0 开销直接返回空）
TOOLS3000CORE_API DirectoryOpusSnapshot queryDirectoryOpusPaths(
    HWND dopusListerHwnd,
    uint32_t timeoutMs = 200) noexcept;

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_DIRECTORYOPUSHELPER_H
