#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinImageContextMenu.h — Windows 资源管理器图片右键「贴图到屏幕」注册与加载引擎
//
// 职责:
//   - 在 HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage
//     按需写入/清理图片文件右键菜单（纯当前用户 HKCU，零 UAC 提权，干净卸载无残留）
//   - 统一提供支持完整 Unicode 路径（含中文/空格）的图片文件安全解码器（OpenCV + WIC 兜底），
//     供 `--pin-image "<path>"` 与 `capture.pinImageFile` IPC 共用
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINIMAGECONTEXTMENU_H
#define TOOLS3000_CAPTURE_PINIMAGECONTEXTMENU_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <windows.h>
#include <opencv2/core.hpp>
#include <filesystem>
#include <string>

namespace tools3000::capture {

class PinImageContextMenu {
public:
    static constexpr const wchar_t* kRegSubKey =
        L"Software\\Classes\\SystemFileAssociations\\image\\shell\\Tools3000PinImage";
    static constexpr const wchar_t* kCliFlag = L"--pin-image";
    static constexpr const wchar_t* kCliRequestFileName = L"pin_image_cli_request.json";
    static constexpr const wchar_t* kCliBroadcastMsgName = L"Tools3000_PinImageCliRequest";

    /// 构造标准右键命令字符串: "<exePath>" --pin-image "%1"
    static std::wstring buildShellCommand(const std::wstring& exePath);

    /// 同步写入或清理 HKCU 图片文件右键「贴图到屏幕」菜单项（支持测试传入自定义 subKeyOverride）
    static bool syncExplorerContextMenu(
        bool enabled,
        const std::wstring& exePath = {},
        const std::wstring& menuLabel = {},
        const wchar_t* subKeyOverride = nullptr);

    /// 查询当前用户注册表是否已注册图片右键菜单项
    static bool isExplorerContextMenuRegistered(const wchar_t* subKeyOverride = nullptr);

    /// 安全解码任意本地图片文件为 4 通道 BGRA（支持中文/Unicode 路径、PNG/JPG/BMP/WebP/TIFF/GIF/ICO 等）
    static bool loadImageFileAsBgra(const std::filesystem::path& filePath, cv::Mat& outBgra);
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINIMAGECONTEXTMENU_H
