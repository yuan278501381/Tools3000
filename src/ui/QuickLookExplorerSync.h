#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickLookExplorerSync.h — QuickLook 与 Windows 资源管理器/桌面双向视图联动
//
// 核心职责:
//   1. 精确识别唤起 QuickLook 前的前台窗口是否为 Windows 资源管理器 (CabinetWClass/ExploreWClass)
//      或系统桌面 (Progman/WorkerW + SHELLDLL_DefView)；
//   2. 在后台 STA COM 线程读取 Explorer 当前活动标签页 (含 Win11 多标签 ShellTabWindowClass)
//      或桌面的真实视图排序列表 (按修改时间/大小/类型/名称等用户所见真实顺序)；
//   3. 切图时通过 IFolderView::SelectItem 后台静默联动资源管理器高亮选中并滚至可见，
//      绝不抢夺 QuickLook 前台焦点，绝不阻塞 UI 线程与低级键盘钩子。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_QUICKLOOKEXPLORERSYNC_H
#define TOOLS3000_UI_QUICKLOOKEXPLORERSYNC_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <wrl/client.h>
#include <exdisp.h>
#include <oleauto.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <shlwapi.h>

#include <algorithm>
#include <filesystem>
#include <string>
#include <string_view>
#include <vector>

#include "ui/QuickLookNavigation.h"

namespace tools3000::ui {

inline constexpr size_t kMaxExplorerSyncedItems = 10000;

namespace detail {

struct ScopedQuickLookStaCom {
    HRESULT hr = E_FAIL;
    ScopedQuickLookStaCom() noexcept {
        hr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
    ~ScopedQuickLookStaCom() noexcept {
        if (SUCCEEDED(hr)) {
            CoUninitialize();
        }
    }
};

inline bool hasDesktopShellDefViewChild(HWND root) noexcept {
    if (!root || !IsWindow(root)) return false;
    return FindWindowExW(root, nullptr, L"SHELLDLL_DefView", nullptr) != nullptr;
}

inline HWND findActiveExplorerTabHwnd(HWND explorerRoot) noexcept {
    if (!explorerRoot || !IsWindow(explorerRoot)) return nullptr;

    // 1. 沿 Explorer 线程当前焦点控件向上回溯所属 ShellTabWindowClass（Win11 23H2/24H2 多标签最精准）
    const DWORD tid = GetWindowThreadProcessId(explorerRoot, nullptr);
    GUITHREADINFO gti{};
    gti.cbSize = sizeof(gti);
    if (tid != 0 && GetGUIThreadInfo(tid, &gti) && gti.hwndFocus) {
        for (HWND cur = gti.hwndFocus; cur && cur != explorerRoot; cur = GetParent(cur)) {
            wchar_t cls[128]{};
            if (GetClassNameW(cur, cls, 128) > 0 && _wcsicmp(cls, L"ShellTabWindowClass") == 0) {
                return cur;
            }
        }
    }

    // 2. 次选可见的 ShellTabWindowClass 子窗（规避命中后台隐藏标签页）
    HWND fallbackFirst = nullptr;
    for (HWND tab = FindWindowExW(explorerRoot, nullptr, L"ShellTabWindowClass", nullptr);
         tab != nullptr;
         tab = FindWindowExW(explorerRoot, tab, L"ShellTabWindowClass", nullptr)) {
        if (!fallbackFirst) fallbackFirst = tab;
        if (IsWindowVisible(tab)) {
            return tab;
        }
    }
    return fallbackFirst;
}

inline std::wstring resolveShellItemNormalizedPath(IShellItem* item) {
    if (!item) return {};
    PWSTR pszPath = nullptr;
    if (FAILED(item->GetDisplayName(SIGDN_FILESYSPATH, &pszPath)) || !pszPath) {
        return {};
    }
    std::wstring resolved = normalizePreviewFilePath(pszPath);
    CoTaskMemFree(pszPath);
    return resolved;
}

inline bool pathsEqualIgnoreCase(const std::wstring& a, const std::wstring& b) noexcept {
    return !a.empty() && a.size() == b.size() && _wcsicmp(a.c_str(), b.c_str()) == 0;
}

template <typename Fn>
inline bool withExplorerFolderView(HWND sourceExplorerHwnd, bool isDesktop, Fn&& fn) {
    if (!sourceExplorerHwnd || !IsWindow(sourceExplorerHwnd)) {
        return false;
    }

    ScopedQuickLookStaCom comGuard;
    Microsoft::WRL::ComPtr<IShellWindows> shellWindows;
    HRESULT hr = CoCreateInstance(
        CLSID_ShellWindows, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&shellWindows));
    if (FAILED(hr) || !shellWindows) {
        return false;
    }

    if (isDesktop) {
        VARIANT vEmpty;
        VariantInit(&vEmpty);
        long lhwnd = 0;
        Microsoft::WRL::ComPtr<IDispatch> desktopDisp;
        hr = shellWindows->FindWindowSW(
            &vEmpty, &vEmpty, SWC_DESKTOP, &lhwnd, SWFO_NEEDDISPATCH, &desktopDisp);
        if (SUCCEEDED(hr) && desktopDisp) {
            Microsoft::WRL::ComPtr<IServiceProvider> sp;
            Microsoft::WRL::ComPtr<IShellBrowser> sb;
            Microsoft::WRL::ComPtr<IShellView> sv;
            Microsoft::WRL::ComPtr<IFolderView> fv;
            if (SUCCEEDED(desktopDisp.As(&sp)) && sp &&
                SUCCEEDED(sp->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&sb))) && sb &&
                SUCCEEDED(sb->QueryActiveShellView(&sv)) && sv &&
                SUCCEEDED(sv.As(&fv)) && fv) {
                return fn(fv.Get());
            }
        }
        return false;
    }

    const HWND activeTab = findActiveExplorerTabHwnd(sourceExplorerHwnd);
    long count = 0;
    if (FAILED(shellWindows->get_Count(&count)) || count <= 0) {
        return false;
    }

    Microsoft::WRL::ComPtr<IFolderView> fallbackView;
    for (long i = 0; i < count; ++i) {
        VARIANT vi;
        VariantInit(&vi);
        vi.vt = VT_I4;
        vi.lVal = i;
        Microsoft::WRL::ComPtr<IDispatch> disp;
        const HRESULT itemHr = shellWindows->Item(vi, &disp);
        VariantClear(&vi);
        if (FAILED(itemHr) || !disp) continue;

        Microsoft::WRL::ComPtr<IWebBrowserApp> app;
        if (FAILED(disp.As(&app)) || !app) continue;

        HWND hwnd = nullptr;
        app->get_HWND(reinterpret_cast<SHANDLE_PTR*>(&hwnd));
        if (!hwnd) continue;

        if (hwnd != sourceExplorerHwnd &&
            !IsChild(hwnd, sourceExplorerHwnd) &&
            !IsChild(sourceExplorerHwnd, hwnd)) {
            continue;
        }

        Microsoft::WRL::ComPtr<IServiceProvider> sp;
        if (FAILED(disp.As(&sp)) || !sp) continue;

        Microsoft::WRL::ComPtr<IShellBrowser> sb;
        if (FAILED(sp->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&sb))) || !sb) continue;

        HWND browserHwnd = nullptr;
        (void)sb->GetWindow(&browserHwnd);
        const bool exactTabMatch = (!activeTab) || (browserHwnd == activeTab);
        const bool sameTopWindow = (browserHwnd == sourceExplorerHwnd || !browserHwnd);
        if (!exactTabMatch && !sameTopWindow) {
            continue;
        }

        Microsoft::WRL::ComPtr<IShellView> sv;
        if (FAILED(sb->QueryActiveShellView(&sv)) || !sv) continue;

        Microsoft::WRL::ComPtr<IFolderView> fv;
        if (FAILED(sv.As(&fv)) || !fv) continue;

        if (exactTabMatch) {
            return fn(fv.Get());
        }
        if (!fallbackView) {
            fallbackView = fv;
        }
    }

    if (fallbackView) {
        return fn(fallbackView.Get());
    }
    return false;
}

}  // namespace detail

/// 检查给定窗口是否属于 Windows 资源管理器或系统桌面；若是则输出其顶层根窗口与桌面标记
inline bool resolveExplorerOrDesktopRoot(HWND hwnd, HWND& outRootHwnd, bool& outIsDesktop) noexcept {
    outRootHwnd = nullptr;
    outIsDesktop = false;
    if (!hwnd || !IsWindow(hwnd)) return false;

    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (!root || !IsWindow(root)) root = hwnd;

    wchar_t cls[128]{};
    if (GetClassNameW(root, cls, static_cast<int>(std::size(cls))) <= 0) {
        return false;
    }

    if (_wcsicmp(cls, L"CabinetWClass") == 0 || _wcsicmp(cls, L"ExploreWClass") == 0) {
        outRootHwnd = root;
        outIsDesktop = false;
        return true;
    }
    if (_wcsicmp(cls, L"Progman") == 0 ||
        (_wcsicmp(cls, L"WorkerW") == 0 && detail::hasDesktopShellDefViewChild(root))) {
        outRootHwnd = root;
        outIsDesktop = true;
        return true;
    }
    return false;
}

/// 读取来源 Explorer 活动标签页或桌面的真实视图排序文件列表（后台 STA 线程调用）。
/// 仅当 anchorFilePath 确实存在于该视图中时返回完整有序列表，避免标签页切换或失配导致错序。
inline std::vector<std::wstring> queryExplorerOrderedFiles(
    HWND sourceExplorerHwnd,
    const std::wstring& anchorFilePath) {
    HWND rootHwnd = nullptr;
    bool isDesktop = false;
    if (!resolveExplorerOrDesktopRoot(sourceExplorerHwnd, rootHwnd, isDesktop)) {
        return {};
    }
    const std::wstring normalizedAnchor = normalizePreviewFilePath(anchorFilePath);
    if (normalizedAnchor.empty()) {
        return {};
    }

    std::vector<std::wstring> ordered;
    bool containsAnchor = false;

    const bool ok = detail::withExplorerFolderView(rootHwnd, isDesktop, [&](IFolderView* fv) -> bool {
        if (!fv) return false;

        int viewCount = 0;
        if (FAILED(fv->ItemCount(SVGIO_ALLVIEW, &viewCount)) || viewCount <= 0) {
            return false;
        }
        const size_t limit = (std::min)(static_cast<size_t>(viewCount), kMaxExplorerSyncedItems);
        ordered.reserve(limit);

        // 优先通过 IShellItemArray 按 SVGIO_ALLVIEW 真实视图顺序批量提取（兼容 Win11 图库/搜索/库）
        Microsoft::WRL::ComPtr<IShellItemArray> items;
        if (SUCCEEDED(fv->Items(SVGIO_ALLVIEW, IID_PPV_ARGS(&items))) && items) {
            DWORD arrCount = 0;
            if (SUCCEEDED(items->GetCount(&arrCount)) && arrCount > 0) {
                const DWORD scanCount = static_cast<DWORD>(
                    (std::min)(static_cast<size_t>(arrCount), kMaxExplorerSyncedItems));
                for (DWORD i = 0; i < scanCount; ++i) {
                    Microsoft::WRL::ComPtr<IShellItem> item;
                    if (FAILED(items->GetItemAt(i, &item)) || !item) continue;
                    std::wstring path = detail::resolveShellItemNormalizedPath(item.Get());
                    if (path.empty()) continue;
                    if (!containsAnchor && detail::pathsEqualIgnoreCase(path, normalizedAnchor)) {
                        containsAnchor = true;
                    }
                    ordered.push_back(std::move(path));
                }
                return !ordered.empty();
            }
        }

        // 回退路径：通过 IShellFolder + IFolderView::Item(i) 逐项提取真实视图顺序
        Microsoft::WRL::ComPtr<IShellFolder> shellFolder;
        if (FAILED(fv->GetFolder(IID_PPV_ARGS(&shellFolder))) || !shellFolder) {
            return false;
        }
        for (int i = 0; i < static_cast<int>(limit); ++i) {
            PITEMID_CHILD pidlItem = nullptr;
            if (FAILED(fv->Item(i, &pidlItem)) || !pidlItem) continue;
            Microsoft::WRL::ComPtr<IShellItem> item;
            const HRESULT createHr = SHCreateItemWithParent(
                nullptr, shellFolder.Get(), pidlItem, IID_PPV_ARGS(&item));
            CoTaskMemFree(pidlItem);
            if (FAILED(createHr) || !item) continue;
            std::wstring path = detail::resolveShellItemNormalizedPath(item.Get());
            if (path.empty()) continue;
            if (!containsAnchor && detail::pathsEqualIgnoreCase(path, normalizedAnchor)) {
                containsAnchor = true;
            }
            ordered.push_back(std::move(path));
        }
        return !ordered.empty();
    });

    if (!ok || !containsAnchor) {
        return {};
    }
    return ordered;
}

/// 在后台 STA 线程将来源 Explorer 活动标签页或桌面的选中高亮静默联动至 targetFilePath（不抢占前台焦点）
inline bool syncExplorerSelectionToPath(HWND sourceExplorerHwnd, const std::wstring& targetFilePath) {
    HWND rootHwnd = nullptr;
    bool isDesktop = false;
    if (!resolveExplorerOrDesktopRoot(sourceExplorerHwnd, rootHwnd, isDesktop)) {
        return false;
    }
    const std::wstring normalizedTarget = normalizePreviewFilePath(targetFilePath);
    if (normalizedTarget.empty()) {
        return false;
    }

    return detail::withExplorerFolderView(rootHwnd, isDesktop, [&](IFolderView* fv) -> bool {
        if (!fv) return false;

        int viewCount = 0;
        if (FAILED(fv->ItemCount(SVGIO_ALLVIEW, &viewCount)) || viewCount <= 0) {
            return false;
        }
        const int scanLimit = static_cast<int>(
            (std::min)(static_cast<size_t>(viewCount), kMaxExplorerSyncedItems));

        int matchedIndex = -1;

        // 当 IShellItemArray 总数与 IFolderView 视图总数 1:1 严格一致时，可直接按真实下标匹配
        Microsoft::WRL::ComPtr<IShellItemArray> items;
        if (SUCCEEDED(fv->Items(SVGIO_ALLVIEW, IID_PPV_ARGS(&items))) && items) {
            DWORD arrCount = 0;
            if (SUCCEEDED(items->GetCount(&arrCount)) &&
                static_cast<int>(arrCount) == viewCount) {
                for (int i = 0; i < scanLimit; ++i) {
                    Microsoft::WRL::ComPtr<IShellItem> item;
                    if (FAILED(items->GetItemAt(static_cast<DWORD>(i), &item)) || !item) continue;
                    const std::wstring path = detail::resolveShellItemNormalizedPath(item.Get());
                    if (detail::pathsEqualIgnoreCase(path, normalizedTarget)) {
                        matchedIndex = i;
                        break;
                    }
                }
            }
        }

        // 若未命中或数组计数与视图项数存在差异，直接按 IFolderView::Item(i) 精确索引兜底
        if (matchedIndex < 0) {
            Microsoft::WRL::ComPtr<IShellFolder> shellFolder;
            if (SUCCEEDED(fv->GetFolder(IID_PPV_ARGS(&shellFolder))) && shellFolder) {
                for (int i = 0; i < scanLimit; ++i) {
                    PITEMID_CHILD pidlItem = nullptr;
                    if (FAILED(fv->Item(i, &pidlItem)) || !pidlItem) continue;
                    Microsoft::WRL::ComPtr<IShellItem> item;
                    const HRESULT createHr = SHCreateItemWithParent(
                        nullptr, shellFolder.Get(), pidlItem, IID_PPV_ARGS(&item));
                    CoTaskMemFree(pidlItem);
                    if (FAILED(createHr) || !item) continue;
                    const std::wstring path = detail::resolveShellItemNormalizedPath(item.Get());
                    if (detail::pathsEqualIgnoreCase(path, normalizedTarget)) {
                        matchedIndex = i;
                        break;
                    }
                }
            }
        }

        if (matchedIndex < 0) {
            return false;
        }

        constexpr UINT kSelectFlags =
            SVSI_SELECT | SVSI_DESELECTOTHERS | SVSI_ENSUREVISIBLE | SVSI_FOCUSED;
        return SUCCEEDED(fv->SelectItem(matchedIndex, kSelectFlags));
    });
}

/// 在给定有序路径列表中按 delta (+1/-1) 解析相邻路径（未找到返回空串）
inline std::wstring resolveOrderedSiblingPath(
    const std::vector<std::wstring>& orderedPaths,
    const std::wstring& currentFilePath,
    int delta) {
    if (orderedPaths.empty() || delta == 0) return {};
    const std::wstring normalizedCurrent = normalizePreviewFilePath(currentFilePath);
    if (normalizedCurrent.empty()) return {};

    int currentIdx = -1;
    for (size_t i = 0; i < orderedPaths.size(); ++i) {
        if (detail::pathsEqualIgnoreCase(orderedPaths[i], normalizedCurrent)) {
            currentIdx = static_cast<int>(i);
            break;
        }
    }
    if (currentIdx < 0) {
        return {};
    }
    const int total = static_cast<int>(orderedPaths.size());
    const int step = (delta > 0) ? 1 : -1;
    const int nextIdx = (currentIdx + step + total) % total;
    return orderedPaths[static_cast<size_t>(nextIdx)];
}

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_QUICKLOOKEXPLORERSYNC_H
