#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// FileManagerAdapterRegistry.h — 第三方文件管理器探测统一适配器注册表 (SSOT)
//
// 架构职责 (Issue #412):
//   1. 单一事实源：集中维护 Windows 原生资源管理器与全部主流第三方文件管理器的
//      进程名、顶层窗口类名、弹窗排除规则、支持等级 (SupportTier) 与探测策略路由。
//   2. 零循环依赖：纯 C++20 头文件（仅依赖标准库），供 Tools3000Core (ActiveFolderDetector)
//      与 Plugin_DialogEnhancer (ExplorerTracker) 共同消费，彻底消除双份清单割裂。
//   3. 开放封闭 (OCP)：新增第三方文件管理器仅需向注册表追加一条描述符即可全域联动。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_FILEMANAGERADAPTERREGISTRY_H
#define TOOLS3000_CORE_UTILS_FILEMANAGERADAPTERREGISTRY_H

#include <array>
#include <cstddef>
#include <cstdint>
#include <string_view>

namespace tools3000::core {

/// 文件管理器集成支持等级分级（用于诊断面板、超时预算与降级策略路由）
enum class SupportTier : uint8_t {
    NativeApi = 0,           // 官方/系统原生协议（Explorer IShellWindows / DOpus dopusrt / Arke Pipe）
    FrameworkProbe = 1,      // 标准控件句柄 / UIA 控件树精准探测（TC / XYplorer / Q-Dir / OneCommander / Files 等）
    TitleAndStateProbe = 2,  // 纯自绘无/弱 UIA 管理器，采用多通道标题 + 状态文件 + 有界 UIA + 句柄兜底（RustyFiles）
};

/// 活动目录探测主策略分类
enum class ProbeStrategy : uint8_t {
    None = 0,
    ShellCom = 1,
    DopusRtAndWin32 = 2,
    ArkePipe = 3,
    OneCommanderUia = 4,
    Win32ChildControl = 5,
    ModernUiaAndTitle = 6,
    RustyFilesMultiChannel = 7,
};

/// 统一文件管理器规范枚举（SSOT）
enum class FileManagerKind : uint8_t {
    None = 0,
    WindowsExplorer = 1,
    DirectoryOpus = 2,
    TotalCommander = 3,
    Xyplorer = 4,
    QDir = 5,
    FilesApp = 6,
    OneCommander = 7,
    FreeCommander = 8,
    DoubleCommander = 9,
    Tablacus = 10,
    MultiCommander = 11,
    ExplorerPlusPlus = 12,
    FilePilot = 13,
    Arke = 14,
    RustyFiles = 15,
    WinRar = 16,
};

/// 单个文件管理器适配器的静态元数据描述符
struct FileManagerDescriptor {
    FileManagerKind kind = FileManagerKind::None;
    std::string_view id;
    std::string_view displayName;
    SupportTier supportTier = SupportTier::FrameworkProbe;
    ProbeStrategy probeStrategy = ProbeStrategy::None;
    bool supportsAsyncFallback = false;
    bool isRealFileManager = true;
    bool excludeSystemDialogClass = true;
    bool requireWindowClassMatch = false;
    std::array<std::string_view, 4> processNamesLower{};
    size_t processNameCount = 0;
    std::array<std::wstring_view, 3> windowClasses{};
    size_t windowClassCount = 0;
    std::array<std::wstring_view, 2> excludedWindowClasses{};
    size_t excludedClassCount = 0;
};

namespace fm_registry_detail {

inline constexpr char toLowerAsciiChar(char ch) noexcept {
    return (ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch + ('a' - 'A')) : ch;
}

inline constexpr wchar_t toLowerAsciiWChar(wchar_t ch) noexcept {
    return (ch >= L'A' && ch <= L'Z') ? static_cast<wchar_t>(ch + (L'a' - L'A')) : ch;
}

inline constexpr bool equalsAsciiIgnoreCaseA(std::string_view a, std::string_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (toLowerAsciiChar(a[i]) != toLowerAsciiChar(b[i])) return false;
    }
    return true;
}

inline constexpr bool equalsAsciiIgnoreCaseW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (toLowerAsciiWChar(a[i]) != toLowerAsciiWChar(b[i])) return false;
    }
    return true;
}

inline constexpr bool equalsAsciiIgnoreCaseWA(std::wstring_view w, std::string_view a) noexcept {
    if (w.size() != a.size()) return false;
    for (size_t i = 0; i < w.size(); ++i) {
        const wchar_t wc = toLowerAsciiWChar(w[i]);
        const unsigned char ac = static_cast<unsigned char>(toLowerAsciiChar(a[i]));
        if (wc != static_cast<wchar_t>(ac)) return false;
    }
    return true;
}

inline constexpr std::string_view baseFileNameA(std::string_view raw) noexcept {
    const size_t sep = raw.find_last_of("\\/");
    return (sep == std::string_view::npos) ? raw : raw.substr(sep + 1);
}

inline constexpr std::wstring_view baseFileNameW(std::wstring_view raw) noexcept {
    const size_t sep = raw.find_last_of(L"\\/");
    return (sep == std::wstring_view::npos) ? raw : raw.substr(sep + 1);
}

inline constexpr bool isSystemTransientDialogOrTooltipW(std::wstring_view className) noexcept {
    return className == L"#32770" ||
           className == L"#32768" ||
           equalsAsciiIgnoreCaseW(className, L"tooltips_class32");
}

inline constexpr bool isSystemTransientDialogOrTooltipA(std::string_view className) noexcept {
    return className == "#32770" ||
           className == "#32768" ||
           equalsAsciiIgnoreCaseA(className, "tooltips_class32");
}

inline constexpr std::array<FileManagerDescriptor, 16> kFileManagerDescriptors = {{
    {
        FileManagerKind::WindowsExplorer,
        "explorer",
        "Windows File Explorer",
        SupportTier::NativeApi,
        ProbeStrategy::ShellCom,
        /*supportsAsyncFallback=*/false,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/true,  // 避免将桌面 Progman/WorkerW 与任务栏 Shell_TrayWnd 误判为资源管理器
        {"explorer.exe", "", "", ""},
        1,
        {L"CabinetWClass", L"ExploreWClass", L""},
        2,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::DirectoryOpus,
        "dopus",
        "Directory Opus",
        SupportTier::NativeApi,
        ProbeStrategy::DopusRtAndWin32,
        /*supportsAsyncFallback=*/true,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"dopus.exe", "", "", ""},
        1,
        {L"dopus.lister", L"", L""},
        1,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::Arke,
        "arke",
        "Arke",
        SupportTier::NativeApi,
        ProbeStrategy::ArkePipe,
        /*supportsAsyncFallback=*/true,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"arke.exe", "", "", ""},
        1,
        {L"ArkeWindow", L"", L""},
        1,
        {L"ArkeWindow.Popup", L""},
        1,
    },
    {
        FileManagerKind::TotalCommander,
        "totalcmd",
        "Total Commander",
        SupportTier::FrameworkProbe,
        ProbeStrategy::Win32ChildControl,
        /*supportsAsyncFallback=*/false,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"totalcmd.exe", "totalcmd64.exe", "", ""},
        2,
        {L"TTOTAL_CMD", L"", L""},
        1,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::Xyplorer,
        "xyplorer",
        "XYplorer",
        SupportTier::FrameworkProbe,
        ProbeStrategy::Win32ChildControl,
        /*supportsAsyncFallback=*/false,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"xyplorer.exe", "", "", ""},
        1,
        {L"", L"", L""},
        0,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::QDir,
        "qdir",
        "Q-Dir",
        SupportTier::FrameworkProbe,
        ProbeStrategy::Win32ChildControl,
        /*supportsAsyncFallback=*/false,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"q-dir.exe", "q-dir_x64.exe", "q-dir_x86.exe", ""},
        3,
        {L"", L"", L""},
        0,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::OneCommander,
        "onecommander",
        "OneCommander",
        SupportTier::FrameworkProbe,
        ProbeStrategy::OneCommanderUia,
        /*supportsAsyncFallback=*/true,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"onecommander.exe", "onecommanderv3.exe", "onecommander.v3.exe", ""},
        3,
        {L"", L"", L""},
        0,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::FilesApp,
        "files",
        "Files App",
        SupportTier::FrameworkProbe,
        ProbeStrategy::ModernUiaAndTitle,
        /*supportsAsyncFallback=*/true,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"files.exe", "files-dev.exe", "files-preview.exe", ""},
        3,
        {L"", L"", L""},
        0,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::FreeCommander,
        "freecommander",
        "FreeCommander",
        SupportTier::FrameworkProbe,
        ProbeStrategy::ModernUiaAndTitle,
        /*supportsAsyncFallback=*/true,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"freecommander.exe", "freecommanderxe.exe", "", ""},
        2,
        {L"", L"", L""},
        0,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::DoubleCommander,
        "doublecmd",
        "Double Commander",
        SupportTier::FrameworkProbe,
        ProbeStrategy::ModernUiaAndTitle,
        /*supportsAsyncFallback=*/true,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"doublecmd.exe", "", "", ""},
        1,
        {L"", L"", L""},
        0,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::Tablacus,
        "tablacus",
        "Tablacus Explorer",
        SupportTier::FrameworkProbe,
        ProbeStrategy::ModernUiaAndTitle,
        /*supportsAsyncFallback=*/true,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"te64.exe", "te32.exe", "tablacus.exe", ""},
        3,
        {L"", L"", L""},
        0,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::MultiCommander,
        "multicommander",
        "Multi Commander",
        SupportTier::FrameworkProbe,
        ProbeStrategy::ModernUiaAndTitle,
        /*supportsAsyncFallback=*/true,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"multicommander.exe", "", "", ""},
        1,
        {L"", L"", L""},
        0,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::ExplorerPlusPlus,
        "explorerpp",
        "Explorer++",
        SupportTier::FrameworkProbe,
        ProbeStrategy::ModernUiaAndTitle,
        /*supportsAsyncFallback=*/true,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"explorer++.exe", "", "", ""},
        1,
        {L"", L"", L""},
        0,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::FilePilot,
        "filepilot",
        "File Pilot",
        SupportTier::FrameworkProbe,
        ProbeStrategy::ModernUiaAndTitle,
        /*supportsAsyncFallback=*/true,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"fpilot.exe", "", "", ""},
        1,
        {L"", L"", L""},
        0,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::RustyFiles,
        "rustyfiles",
        "RustyFiles",
        SupportTier::TitleAndStateProbe,
        ProbeStrategy::RustyFilesMultiChannel,
        /*supportsAsyncFallback=*/true,
        /*isRealFileManager=*/true,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"rustyfiles.exe", "", "", ""},
        1,
        {L"", L"", L""},
        0,
        {L"", L""},
        0,
    },
    {
        FileManagerKind::WinRar,
        "winrar",
        "WinRAR",
        SupportTier::FrameworkProbe,
        ProbeStrategy::Win32ChildControl,
        /*supportsAsyncFallback=*/false,
        /*isRealFileManager=*/false,
        /*excludeSystemDialogClass=*/true,
        /*requireWindowClassMatch=*/false,
        {"winrar.exe", "", "", ""},
        1,
        {L"WinRarWindow", L"", L""},
        1,
        {L"", L""},
        0,
    },
}};

}  // namespace fm_registry_detail

/// 第三方文件管理器适配器统一注册表 (SSOT)
class FileManagerAdapterRegistry {
public:
    static constexpr size_t kDescriptorCount = fm_registry_detail::kFileManagerDescriptors.size();

    static constexpr const std::array<FileManagerDescriptor, kDescriptorCount>& descriptors() noexcept {
        return fm_registry_detail::kFileManagerDescriptors;
    }

    static constexpr const FileManagerDescriptor* findDescriptor(FileManagerKind kind) noexcept {
        if (kind == FileManagerKind::None) return nullptr;
        for (const auto& desc : fm_registry_detail::kFileManagerDescriptors) {
            if (desc.kind == kind) {
                return &desc;
            }
        }
        return nullptr;
    }

    static constexpr SupportTier supportTierOf(FileManagerKind kind) noexcept {
        if (const auto* desc = findDescriptor(kind)) {
            return desc->supportTier;
        }
        return SupportTier::TitleAndStateProbe;
    }

    static constexpr ProbeStrategy probeStrategyOf(FileManagerKind kind) noexcept {
        if (const auto* desc = findDescriptor(kind)) {
            return desc->probeStrategy;
        }
        return ProbeStrategy::None;
    }

    static constexpr bool isSupported(FileManagerKind kind) noexcept {
        return kind != FileManagerKind::None;
    }

    static constexpr bool isRealFileManager(FileManagerKind kind) noexcept {
        if (const auto* desc = findDescriptor(kind)) {
            return desc->isRealFileManager;
        }
        return false;
    }

    static constexpr bool supportsAsyncFallback(FileManagerKind kind) noexcept {
        if (const auto* desc = findDescriptor(kind)) {
            return desc->supportsAsyncFallback;
        }
        return false;
    }

    /// 统一识别入口（宽字符进程名/完整路径 + 窗口类名，零 I/O）
    static FileManagerKind identifyFileManager(
        std::wstring_view procNameOrPath,
        std::wstring_view className = {}) noexcept {
        // 1. 优先拦截显式排除的弹出/辅助窗口类名（如 ArkeWindow.Popup）
        if (!className.empty()) {
            for (const auto& desc : fm_registry_detail::kFileManagerDescriptors) {
                for (size_t i = 0; i < desc.excludedClassCount; ++i) {
                    if (fm_registry_detail::equalsAsciiIgnoreCaseW(className, desc.excludedWindowClasses[i])) {
                        return FileManagerKind::None;
                    }
                }
            }
            // 2. 高置信度专属窗口类名直匹配（支持仅传 className 时的零进程名查询快路径）
            for (const auto& desc : fm_registry_detail::kFileManagerDescriptors) {
                for (size_t i = 0; i < desc.windowClassCount; ++i) {
                    if (fm_registry_detail::equalsAsciiIgnoreCaseW(className, desc.windowClasses[i])) {
                        return desc.kind;
                    }
                }
            }
        }

        const std::wstring_view baseProc = fm_registry_detail::baseFileNameW(procNameOrPath);
        if (baseProc.empty()) {
            return FileManagerKind::None;
        }

        const bool isTransientDialog = fm_registry_detail::isSystemTransientDialogOrTooltipW(className);
        for (const auto& desc : fm_registry_detail::kFileManagerDescriptors) {
            if (desc.requireWindowClassMatch) {
                continue;
            }
            for (size_t i = 0; i < desc.processNameCount; ++i) {
                if (fm_registry_detail::equalsAsciiIgnoreCaseWA(baseProc, desc.processNamesLower[i])) {
                    if (desc.excludeSystemDialogClass && isTransientDialog) {
                        return FileManagerKind::None;
                    }
                    return desc.kind;
                }
            }
        }
        return FileManagerKind::None;
    }

    /// 统一识别入口（UTF-8 进程名/完整路径 + 宽字符窗口类名，供 Win32 GetClassNameW + WinUtils::getProcessNameFromWindow 复用）
    static FileManagerKind identifyFileManager(
        std::string_view procNameOrPathUtf8,
        std::wstring_view className = {}) noexcept {
        if (!className.empty()) {
            for (const auto& desc : fm_registry_detail::kFileManagerDescriptors) {
                for (size_t i = 0; i < desc.excludedClassCount; ++i) {
                    if (fm_registry_detail::equalsAsciiIgnoreCaseW(className, desc.excludedWindowClasses[i])) {
                        return FileManagerKind::None;
                    }
                }
            }
            for (const auto& desc : fm_registry_detail::kFileManagerDescriptors) {
                for (size_t i = 0; i < desc.windowClassCount; ++i) {
                    if (fm_registry_detail::equalsAsciiIgnoreCaseW(className, desc.windowClasses[i])) {
                        return desc.kind;
                    }
                }
            }
        }

        const std::string_view baseProc = fm_registry_detail::baseFileNameA(procNameOrPathUtf8);
        if (baseProc.empty()) {
            return FileManagerKind::None;
        }

        const bool isTransientDialog = fm_registry_detail::isSystemTransientDialogOrTooltipW(className);
        for (const auto& desc : fm_registry_detail::kFileManagerDescriptors) {
            if (desc.requireWindowClassMatch) {
                continue;
            }
            for (size_t i = 0; i < desc.processNameCount; ++i) {
                if (fm_registry_detail::equalsAsciiIgnoreCaseA(baseProc, desc.processNamesLower[i])) {
                    if (desc.excludeSystemDialogClass && isTransientDialog) {
                        return FileManagerKind::None;
                    }
                    return desc.kind;
                }
            }
        }
        return FileManagerKind::None;
    }

    /// 统一识别入口（UTF-8 进程名/完整路径 + UTF-8 窗口类名）
    static FileManagerKind identifyFileManager(
        std::string_view procNameOrPathUtf8,
        std::string_view classNameUtf8) noexcept {
        if (!classNameUtf8.empty()) {
            for (const auto& desc : fm_registry_detail::kFileManagerDescriptors) {
                for (size_t i = 0; i < desc.excludedClassCount; ++i) {
                    if (fm_registry_detail::equalsAsciiIgnoreCaseWA(desc.excludedWindowClasses[i], classNameUtf8)) {
                        return FileManagerKind::None;
                    }
                }
            }
            for (const auto& desc : fm_registry_detail::kFileManagerDescriptors) {
                for (size_t i = 0; i < desc.windowClassCount; ++i) {
                    if (fm_registry_detail::equalsAsciiIgnoreCaseWA(desc.windowClasses[i], classNameUtf8)) {
                        return desc.kind;
                    }
                }
            }
        }

        const std::string_view baseProc = fm_registry_detail::baseFileNameA(procNameOrPathUtf8);
        if (baseProc.empty()) {
            return FileManagerKind::None;
        }

        const bool isTransientDialog = fm_registry_detail::isSystemTransientDialogOrTooltipA(classNameUtf8);
        for (const auto& desc : fm_registry_detail::kFileManagerDescriptors) {
            if (desc.requireWindowClassMatch) {
                continue;
            }
            for (size_t i = 0; i < desc.processNameCount; ++i) {
                if (fm_registry_detail::equalsAsciiIgnoreCaseA(baseProc, desc.processNamesLower[i])) {
                    if (desc.excludeSystemDialogClass && isTransientDialog) {
                        return FileManagerKind::None;
                    }
                    return desc.kind;
                }
            }
        }
        return FileManagerKind::None;
    }
};

/// 顶层便捷自由函数封装（与 FileManagerAdapterRegistry::identifyFileManager 等价）
inline FileManagerKind identifyFileManager(
    std::wstring_view procNameOrPath,
    std::wstring_view className = {}) noexcept {
    return FileManagerAdapterRegistry::identifyFileManager(procNameOrPath, className);
}

inline FileManagerKind identifyFileManager(
    std::string_view procNameOrPathUtf8,
    std::wstring_view className = {}) noexcept {
    return FileManagerAdapterRegistry::identifyFileManager(procNameOrPathUtf8, className);
}

inline FileManagerKind identifyFileManager(
    std::string_view procNameOrPathUtf8,
    std::string_view classNameUtf8) noexcept {
    return FileManagerAdapterRegistry::identifyFileManager(procNameOrPathUtf8, classNameUtf8);
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_FILEMANAGERADAPTERREGISTRY_H
