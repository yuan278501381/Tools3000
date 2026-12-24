// ─────────────────────────────────────────────────────────────────────────────
// WinUtilsShellShortcuts.cpp — 应用快捷方式 (开始菜单/桌面/任务栏) AUMID 与图标幂等同步
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/WinUtils.h"

#include <windows.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <wrl/client.h>
#include <propsys.h>
#include <propkey.h>
#include <propvarutil.h>
#include <filesystem>
#include <string>
#include <system_error>

namespace tools3000::core {

bool WinUtils::syncSingleShortcutMetadata(const std::wstring& shortcutPath, const std::wstring& aumid, bool forceRefresh) {
    if (shortcutPath.empty() || aumid.empty()) return false;
    std::error_code ec;
    if (!std::filesystem::exists(shortcutPath, ec) || ec) return false;

    Microsoft::WRL::ComPtr<IShellLinkW> pslRead;
    if (FAILED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&pslRead))) || !pslRead) {
        return false;
    }
    Microsoft::WRL::ComPtr<IPersistFile> ppfRead;
    if (FAILED(pslRead.As(&ppfRead)) || !ppfRead) {
        return false;
    }
    if (FAILED(ppfRead->Load(shortcutPath.c_str(), STGM_READ))) {
        return false;
    }

    wchar_t targetBuf[MAX_PATH]{};
    pslRead->GetPath(targetBuf, MAX_PATH, nullptr, 0);
    const std::wstring targetPath(targetBuf);

    wchar_t iconBuf[MAX_PATH]{};
    int iconIdx = 0;
    pslRead->GetIconLocation(iconBuf, MAX_PATH, &iconIdx);

    std::wstring existingAumid;
    Microsoft::WRL::ComPtr<IPropertyStore> ppsRead;
    if (SUCCEEDED(pslRead.As(&ppsRead)) && ppsRead) {
        PROPVARIANT pv;
        PropVariantInit(&pv);
        if (SUCCEEDED(ppsRead->GetValue(PKEY_AppUserModel_ID, &pv))) {
            if ((pv.vt == VT_LPWSTR || pv.vt == VT_BSTR) && pv.pwszVal != nullptr) {
                existingAumid = pv.pwszVal;
            }
        }
        PropVariantClear(&pv);
    }

    // 图标定位严格锚定该快捷方式自身的有效 TargetPath，严禁开发构建目录 (deploy_dist) 或临时测试目录跨路径篡改已安装快捷方式；
    // 统一经 GetLongPathNameW 规范化 8.3 短路径（如 C:\Users\RUNNER~1 -> runneradmin），确保快捷方式比对跨环境严格幂等。
    auto normalizeShortcutPathForCompare = [](const std::wstring& raw) -> std::wstring {
        if (raw.empty()) return {};
        const DWORD needed = GetLongPathNameW(raw.c_str(), nullptr, 0);
        if (needed > 1 && needed < 32768) {
            std::wstring longPath(static_cast<size_t>(needed), L'\0');
            const DWORD written = GetLongPathNameW(raw.c_str(), longPath.data(), needed);
            if (written > 0 && written < needed) {
                longPath.resize(static_cast<size_t>(written));
                return longPath;
            }
        }
        return raw;
    };

    std::wstring desiredIconPath;
    if (!targetPath.empty() && std::filesystem::exists(targetPath, ec) && !ec) {
        desiredIconPath = normalizeShortcutPathForCompare(targetPath);
    }
    const std::wstring normalizedExistingIcon = normalizeShortcutPathForCompare(iconBuf);

    const bool needAumid = (existingAumid != aumid);
    const bool needIcon = !desiredIconPath.empty() &&
        (forceRefresh || iconIdx != 0 || _wcsicmp(normalizedExistingIcon.c_str(), desiredIconPath.c_str()) != 0);

    if (!needAumid && !needIcon) {
        return false;
    }

    // 释放只读句柄后再以读写模式打开并原子落盘
    ppsRead.Reset();
    ppfRead.Reset();
    pslRead.Reset();

    Microsoft::WRL::ComPtr<IShellLinkW> pslWrite;
    if (FAILED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&pslWrite))) || !pslWrite) {
        return false;
    }
    Microsoft::WRL::ComPtr<IPersistFile> ppfWrite;
    if (FAILED(pslWrite.As(&ppfWrite)) || !ppfWrite) {
        return false;
    }
    if (FAILED(ppfWrite->Load(shortcutPath.c_str(), STGM_READWRITE))) {
        return false;
    }

    if (needAumid) {
        Microsoft::WRL::ComPtr<IPropertyStore> ppsWrite;
        if (SUCCEEDED(pslWrite.As(&ppsWrite)) && ppsWrite) {
            PROPVARIANT pv;
            if (SUCCEEDED(InitPropVariantFromString(aumid.c_str(), &pv))) {
                if (SUCCEEDED(ppsWrite->SetValue(PKEY_AppUserModel_ID, pv))) {
                    ppsWrite->Commit();
                }
                PropVariantClear(&pv);
            }
        }
    }

    if (needIcon) {
        pslWrite->SetIconLocation(desiredIconPath.c_str(), 0);
    }

    if (FAILED(ppfWrite->Save(shortcutPath.c_str(), TRUE))) {
        return false;
    }

    SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, shortcutPath.c_str(), nullptr);
    return true;
}

void WinUtils::syncApplicationShortcuts(bool forceRefresh) {
    // 便携版严格保持零宿主快捷方式副作用，防止临时解压目录污染任务栏/开始菜单图标定位
    if (!forceRefresh && isPortableMode()) {
        return;
    }

    const std::wstring aumid = L"Yy1.Tools3000";
    bool anyUpdated = false;

    // 1. 获取用户及公共目录下的开始菜单与桌面路径
    const int csidls[] = {
        CSIDL_PROGRAMS,
        CSIDL_COMMON_PROGRAMS,
        CSIDL_DESKTOPDIRECTORY,
        CSIDL_COMMON_DESKTOPDIRECTORY
    };

    for (int csidl : csidls) {
        wchar_t folderPath[MAX_PATH]{};
        if (SUCCEEDED(SHGetFolderPathW(nullptr, csidl, nullptr, SHGFP_TYPE_CURRENT, folderPath))) {
            const std::filesystem::path baseDir(folderPath);

            std::filesystem::path toolsLnk = (csidl == CSIDL_PROGRAMS || csidl == CSIDL_COMMON_PROGRAMS)
                ? (baseDir / L"Tools3000" / L"Tools3000.lnk")
                : (baseDir / L"Tools3000.lnk");

            std::error_code ec;
            if (std::filesystem::exists(toolsLnk, ec) && !ec) {
                if (syncSingleShortcutMetadata(toolsLnk.wstring(), aumid, forceRefresh)) {
                    anyUpdated = true;
                }
            }
        }
    }

    // 2. 同步刷新用户已固定在任务栏上的 Tools3000.lnk 快捷方式图标
    wchar_t appDataPath[MAX_PATH]{};
    if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_APPDATA, nullptr, SHGFP_TYPE_CURRENT, appDataPath))) {
        const std::filesystem::path pinnedTaskBarLnk =
            std::filesystem::path(appDataPath) / L"Microsoft" / L"Internet Explorer" /
            L"Quick Launch" / L"User Pinned" / L"TaskBar" / L"Tools3000.lnk";
        std::error_code ec;
        if (std::filesystem::exists(pinnedTaskBarLnk, ec) && !ec) {
            if (syncSingleShortcutMetadata(pinnedTaskBarLnk.wstring(), aumid, forceRefresh)) {
                anyUpdated = true;
            }
        }
    }

    // 仅在实际修复了快捷方式或显式强制刷新 (--update-shortcuts) 时通知 Shell 重刷图标缓存，消除冷启动桌面闪烁
    if (anyUpdated || forceRefresh) {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, nullptr, nullptr);
    }
}

}  // namespace tools3000::core
