#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickLookOfficePdfWorker — 独立隔离进程高保真 Office -> PDF 转换与 LRU 缓存引擎 (L2B)
//
// 架构特性:
//   1. 通过 Tools3000.exe --worker=office-pdf --job="<json>" 在独立短命子进程中执行
//      Office/WPS/LibreOffice 无头转 PDF，零主进程内存与 COM 污染；
//   2. 转换前通过全共享只读句柄复制源文件副本至独立临时工作区，100% 零文件锁保护源文件；
//   3. 优先走 LibreOffice 无头转换（独立 UserInstallation 防并发配置锁冲突），其次走
//      延迟绑定 IDispatch + SEH 保护的 PowerPoint / WPS / Word COM 自动化，绝不关闭用户已开窗口；
//   4. 基于 SHA-256(规范小写路径|文件大小|最后修改时间) 的便携感知磁盘 LRU 缓存（<=24 文件 / <=160MB），
//      二次预览毫秒级直出。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_QUICKLOOKOFFICEPDFWORKER_H
#define TOOLS3000_UI_QUICKLOOKOFFICEPDFWORKER_H

#include <cstdint>
#include <filesystem>
#include <string>
#include <string_view>

namespace tools3000::ui {

struct OfficePdfConvertResult {
    bool ok = false;
    bool unsupportedNoEngine = false;
    bool encrypted = false;
    bool timedOut = false;
    bool fromCache = false;
    std::string engineName;
    std::wstring pdfPath;
    std::string error;
};

/// 判断小写无点号扩展名是否支持通过 Office / LibreOffice 转为高保真 PDF
bool isOfficePdfConvertibleExtension(std::string_view lowerExtNoDot) noexcept;

/// 快速只读探测本机可用转换引擎名称（"LibreOffice" / "PowerPoint" / "WPS" / "Word" / ""）
/// 结果进程内轻量缓存，不启动任何外部进程或 COM 服务器
std::string detectAvailableOfficePdfEngineName();

/// 计算稳定缓存键：SHA-256(规范小写路径 + "|" + fileSize + "|" + lastWriteTimeTicks)
std::string computeOfficePdfCacheKey(
    const std::wstring& normalizedLowerPath,
    uint64_t fileSize,
    uint64_t lastWriteTimeTicks);

/// 获取便携模式感知的 PDF 缓存目录（<WinUtils::getAppDataDirectory()>/cache/ql_office_pdf）
std::filesystem::path getOfficePdfCacheDirectory();

/// 清理指定缓存目录中超限的历史 PDF（按最旧修改时间优先淘汰）
void pruneOfficePdfCacheDirectory(
    const std::filesystem::path& cacheDir,
    size_t maxFiles = 24,
    uint64_t maxTotalBytes = 160ULL * 1024ULL * 1024ULL);

/// 立即中止所有正在进行的隔离 Office-PDF 转换子进程（用于切文件、隐藏 QuickLook 或主进程退出）
void cancelPendingOfficePdfConversions() noexcept;

/// 将指定 Office 文件静默转换为缓存 PDF（命中直接秒返，未命中派发 --worker=office-pdf 隔离短命子进程）
OfficePdfConvertResult convertOfficeFileToCachedPdf(
    const std::wstring& filePath,
    uint32_t timeoutMs = 15000);

/// 独立子进程入口：运行 `--worker=office-pdf --job=<path>`
int runQuickLookOfficePdfWorker(const std::filesystem::path& jobJsonPath);

} // namespace tools3000::ui

#endif // TOOLS3000_UI_QUICKLOOKOFFICEPDFWORKER_H
