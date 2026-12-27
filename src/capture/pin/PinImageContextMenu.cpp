// ─────────────────────────────────────────────────────────────────────────────
// PinImageContextMenu.cpp — Windows 资源管理器图片右键「贴图到屏幕」实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinImageContextMenu.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/ShellIntegrationManager.h"
#include "core/utils/WinUtils.h"

#include <opencv2/imgcodecs.hpp>
#include <opencv2/imgproc.hpp>
#include <shlobj.h>
#include <wincodec.h>
#include <wrl/client.h>

#include <cstdint>
#include <fstream>
#include <vector>

namespace tools3000::capture {

using Microsoft::WRL::ComPtr;

namespace {

bool decodeViaWicAsBgra(const std::filesystem::path& filePath, cv::Mat& outBgra) {
    // 严格遵守 COM 生命周期析构顺序：先声明 ComGuard，在内层作用域持有全部 ComPtr，
    // 确保所有 WIC COM 接口在 CoUninitialize() 之前 100% 释放，杜绝 Windows Server/Win11 卸载崩溃。
    struct ComGuard {
        bool active = false;
        ~ComGuard() {
            if (active) CoUninitialize();
        }
    } guard{false};

    {
        ComPtr<IWICImagingFactory> factory;
        HRESULT hr = CoCreateInstance(
            CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(factory.GetAddressOf()));
        if (hr == CO_E_NOTINITIALIZED) {
            if (SUCCEEDED(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE))) {
                guard.active = true;
                hr = CoCreateInstance(
                    CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(factory.GetAddressOf()));
            }
        }
        if (FAILED(hr) || !factory) return false;

        ComPtr<IWICBitmapDecoder> decoder;
        if (FAILED(factory->CreateDecoderFromFilename(
                filePath.c_str(), nullptr, GENERIC_READ,
                WICDecodeMetadataCacheOnDemand, decoder.GetAddressOf())) || !decoder) {
            return false;
        }

        ComPtr<IWICBitmapFrameDecode> frame;
        if (FAILED(decoder->GetFrame(0, frame.GetAddressOf())) || !frame) {
            return false;
        }

        UINT w = 0, h = 0;
        if (FAILED(frame->GetSize(&w, &h)) || w == 0 || h == 0 || w > 16384 || h > 16384) {
            return false;
        }

        ComPtr<IWICFormatConverter> converter;
        if (FAILED(factory->CreateFormatConverter(converter.GetAddressOf())) || !converter) {
            return false;
        }
        if (FAILED(converter->Initialize(
                frame.Get(), GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone, nullptr, 0.0, WICBitmapPaletteTypeCustom))) {
            return false;
        }

        cv::Mat bgra(static_cast<int>(h), static_cast<int>(w), CV_8UC4);
        const UINT stride = static_cast<UINT>(bgra.step[0]);
        const UINT bufSize = stride * h;
        if (FAILED(converter->CopyPixels(nullptr, stride, bufSize, bgra.data))) {
            return false;
        }
        outBgra = std::move(bgra);
    }
    return !outBgra.empty();
}

} // namespace

std::wstring PinImageContextMenu::buildShellCommand(const std::wstring& exePath) {
    if (exePath.empty()) return {};
    return L"\"" + exePath + L"\" " + std::wstring(kCliFlag) + L" \"%1\"";
}

bool PinImageContextMenu::syncExplorerContextMenu(
    bool enabled,
    const std::wstring& exePath,
    const std::wstring& menuLabel,
    const wchar_t* subKeyOverride) {
    if (!subKeyOverride || !*subKeyOverride) {
        return tools3000::core::ShellIntegrationManager::setActionEnabled(
            tools3000::core::ShellContextAction::PinImage, enabled, false, exePath);
    }

    const wchar_t* targetSubKey = subKeyOverride;
    bool ok = true;

    if (!enabled) {
        const LSTATUS st = RegDeleteTreeW(HKEY_CURRENT_USER, targetSubKey);
        ok = (st == ERROR_SUCCESS || st == ERROR_FILE_NOT_FOUND);
    } else {
        const std::wstring resolvedExe = exePath.empty()
            ? tools3000::core::WinUtils::getExePath().wstring()
            : exePath;
        if (resolvedExe.empty()) {
            return false;
        }
        const std::wstring label = menuLabel.empty()
            ? std::wstring(tools3000::core::trW(L"屏幕贴图 (Tools3000)", L"Pin Image to Screen (Tools3000)"))
            : menuLabel;

        HKEY hKey = nullptr;
        if (RegCreateKeyExW(HKEY_CURRENT_USER, targetSubKey, 0, nullptr, REG_OPTION_NON_VOLATILE,
                            KEY_SET_VALUE | KEY_CREATE_SUB_KEY, nullptr, &hKey, nullptr) != ERROR_SUCCESS) {
            return false;
        }

        auto setSz = [](HKEY k, const wchar_t* name, const std::wstring& val) -> bool {
            const DWORD bytes = static_cast<DWORD>((val.size() + 1) * sizeof(wchar_t));
            return RegSetValueExW(k, name, 0, REG_SZ,
                                  reinterpret_cast<const BYTE*>(val.c_str()), bytes) == ERROR_SUCCESS;
        };

        const std::wstring iconVal = L"\"" + resolvedExe + L"\",0";
        ok = setSz(hKey, L"MUIVerb", label) &&
             setSz(hKey, L"Icon", iconVal) &&
             setSz(hKey, L"MultiSelectModel", L"Single");

        HKEY hCmd = nullptr;
        if (ok && RegCreateKeyExW(hKey, L"command", 0, nullptr, REG_OPTION_NON_VOLATILE,
                                  KEY_SET_VALUE, nullptr, &hCmd, nullptr) == ERROR_SUCCESS) {
            ok = setSz(hCmd, nullptr, buildShellCommand(resolvedExe));
            RegCloseKey(hCmd);
        } else {
            ok = false;
        }
        RegCloseKey(hKey);
    }
    return ok;
}

bool PinImageContextMenu::isExplorerContextMenuRegistered(const wchar_t* subKeyOverride) {
    if (!subKeyOverride || !*subKeyOverride) {
        return tools3000::core::ShellIntegrationManager::isActionRegisteredInRegistry(
            tools3000::core::ShellContextAction::PinImage);
    }

    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, subKeyOverride, 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
        return false;
    }
    RegCloseKey(hKey);
    return true;
}

bool PinImageContextMenu::loadImageFileAsBgra(const std::filesystem::path& filePath, cv::Mat& outBgra) {
    outBgra.release();
    std::error_code ec;
    if (filePath.empty() || !std::filesystem::is_regular_file(filePath, ec) || ec) {
        return false;
    }

    constexpr uintmax_t kMaxImageFileBytes = 64ULL * 1024ULL * 1024ULL;
    const uintmax_t fileSize = std::filesystem::file_size(filePath, ec);
    if (ec || fileSize == 0 || fileSize > kMaxImageFileBytes) {
        return false;
    }

    // 1. 优先二进制流 + OpenCV imdecode（免疫 Windows 非 ANSI/中文路径缺陷）
    std::ifstream ifs(filePath, std::ios::binary);
    if (ifs.is_open()) {
        std::vector<uint8_t> buf(static_cast<size_t>(fileSize));
        if (ifs.read(reinterpret_cast<char*>(buf.data()), static_cast<std::streamsize>(fileSize))) {
            cv::Mat raw = cv::imdecode(buf, cv::IMREAD_UNCHANGED);
            if (!raw.empty() && raw.cols <= 16384 && raw.rows <= 16384) {
                if (raw.depth() == CV_16U) {
                    raw.convertTo(raw, CV_8U, 1.0 / 256.0);
                } else if (raw.depth() != CV_8U) {
                    raw.convertTo(raw, CV_8U);
                }
                if (raw.channels() == 4) {
                    outBgra = std::move(raw);
                    return true;
                }
                if (raw.channels() == 3) {
                    cv::cvtColor(raw, outBgra, cv::COLOR_BGR2BGRA);
                    return !outBgra.empty();
                }
                if (raw.channels() == 1) {
                    cv::cvtColor(raw, outBgra, cv::COLOR_GRAY2BGRA);
                    return !outBgra.empty();
                }
            }
        }
    }

    // 2. WIC 兜底解码（原生支持 GIF / ICO / BMP / TIFF / WebP / HEIF 等系统编解码器格式）
    return decodeViaWicAsBgra(filePath, outBgra);
}

} // namespace tools3000::capture
