/**
 * Tools3000 - High Performance Windows Productivity Suite
 *
 * Copyright (c) 2026 Yy1 (GitHub yuan278501381) <https://github.com/yuan278501381> & Tools3000 contributors
 *
 * Licensed under the GPL-3.0 License.
 */

#pragma once

// 内部高内聚辅助模块：仅由 DialogNavigator.cpp 包含。
// 封装非标准文件对话框（WPS 定制 Qt / Qt5/Qt6 / JetBrains SunAwtDialog）的有界 BFS UIA 探测、
// 地址栏目录读取、折叠态面包屑激活与零全局 SendInput 安全导航逻辑。

#include "DialogEventAndLayoutPolicy.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <uiautomation.h>
#include <wrl/client.h>

#include <algorithm>
#include <deque>
#include <functional>
#include <string>
#include <vector>

namespace tools3000::dialog::detail {

struct NonStandardUiaEditItem {
    NonStandardEditCandidate candidate;
    Microsoft::WRL::ComPtr<IUIAutomationElement> element;
    Microsoft::WRL::ComPtr<IUIAutomationValuePattern> valuePattern;
};

struct NonStandardUiaScanResult {
    bool hasButton{false};
    bool hasFileListOrTree{false};
    bool hasComboBox{false};
    bool hasBreadcrumbAddressContainer{false};
    bool hasLocalPathIndicator{false};
    bool hasCloudKeyword{false};
    bool hasLocalEntryKeyword{false};
    int visitedNodes{0};
    DialogMode detectedMode{DialogMode::Unknown};
    RECT breadcrumbRect{};
    Microsoft::WRL::ComPtr<IUIAutomationElement> breadcrumbElement;
    std::wstring extractedLocalFolder;
    std::vector<NonStandardUiaEditItem> edits;
    NonStandardEditSelection bestEdit{};
};

inline std::wstring fetchUiaBstr(const std::function<HRESULT(BSTR*)>& getter) {
    BSTR bstr = nullptr;
    const HRESULT hr = getter(&bstr);
    if (!bstr) return {};
    std::wstring out;
    if (SUCCEEDED(hr)) {
        out.assign(bstr);
    }
    SysFreeString(bstr);
    return out;
}

inline std::wstring extractLocalDirPathFromNonStandardText(std::wstring_view raw) {
    if (raw.empty()) return {};
    std::wstring cleaned;
    cleaned.reserve(raw.size());
    for (wchar_t ch : raw) {
        if (ch == 0x200E || ch == 0x200F || (ch >= 0x202A && ch <= 0x202E) ||
            (ch >= 0x2066 && ch <= 0x2069)) {
            continue;
        }
        if (ch == L'\r' || ch == L'\n') break;
        cleaned.push_back(ch);
    }
    while (!cleaned.empty() && std::iswspace(cleaned.front())) cleaned.erase(cleaned.begin());
    while (!cleaned.empty() && std::iswspace(cleaned.back())) cleaned.pop_back();
    if (cleaned.empty()) return {};

    size_t startPos = std::wstring::npos;
    for (size_t i = 0; i + 2 < cleaned.size(); ++i) {
        if (std::iswalpha(cleaned[i]) && cleaned[i + 1] == L':' &&
            (cleaned[i + 2] == L'\\' || cleaned[i + 2] == L'/')) {
            if (i == 0 || !std::iswalnum(cleaned[i - 1])) {
                startPos = i;
                break;
            }
        }
    }
    if (startPos == std::wstring::npos) {
        const size_t uncPos = cleaned.find(L"\\\\");
        if (uncPos != std::wstring::npos && uncPos + 3 < cleaned.size() && cleaned[uncPos + 2] != L'\\') {
            startPos = uncPos;
        }
    }
    if (startPos == std::wstring::npos) return {};

    std::wstring cand = cleaned.substr(startPos);
    for (wchar_t& ch : cand) {
        if (ch == L'/') ch = L'\\';
    }
    while (cand.size() > 3 && cand.back() == L'\\') {
        cand.pop_back();
    }
    return cand;
}

inline bool isLocalDirectoryQuickCheckW(const std::wstring& path) noexcept {
    if (path.empty()) return false;
    // UNC 路径避免同步阻塞，按语法合法性快速放行
    if (path.size() >= 4 && path[0] == L'\\' && path[1] == L'\\') {
        return path.find(L'\\', 2) != std::wstring::npos;
    }
    const DWORD attrs = GetFileAttributesW(path.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
}

inline bool isHeavyPrunedUiaControlType(CONTROLTYPEID ct) noexcept {
    return ct == UIA_ListControlTypeId ||
           ct == UIA_TreeControlTypeId ||
           ct == UIA_DataGridControlTypeId ||
           ct == UIA_TableControlTypeId ||
           ct == UIA_ListItemControlTypeId ||
           ct == UIA_TreeItemControlTypeId ||
           ct == UIA_MenuControlTypeId ||
           ct == UIA_MenuBarControlTypeId ||
           ct == UIA_ScrollBarControlTypeId ||
           ct == UIA_HeaderItemControlTypeId ||
           ct == UIA_DocumentControlTypeId;
}

/// 有限深度 BFS UIA 骨架扫描器（节点硬预算 <= 96，严格跳过 List/Tree/DataGrid/Table 内部子项防万级文件卡顿）
inline NonStandardUiaScanResult scanNonStandardDialogBounded(
    IUIAutomation* uia,
    IUIAutomationElement* root,
    HWND dialogHwnd,
    NonStandardDialogKind kind,
    bool isWpsOffice) {
    using Microsoft::WRL::ComPtr;
    NonStandardUiaScanResult result{};
    if (!uia || !root || !dialogHwnd || !IsWindow(dialogHwnd)) {
        return result;
    }

    ComPtr<IUIAutomationTreeWalker> controlWalker;
    if (FAILED(uia->get_ControlViewWalker(&controlWalker)) || !controlWalker) {
        return result;
    }

    RECT dlgRect{};
    const bool hasDlgRect = GetWindowRect(dialogHwnd, &dlgRect) != FALSE &&
                            (dlgRect.right > dlgRect.left) && (dlgRect.bottom > dlgRect.top);
    const float dlgW = hasDlgRect ? static_cast<float>(dlgRect.right - dlgRect.left) : 0.0f;
    const float dlgH = hasDlgRect ? static_cast<float>(dlgRect.bottom - dlgRect.top) : 0.0f;

    constexpr int kMaxVisitedNodes = 96;
    constexpr int kMaxWalkDepth = 6;
    constexpr size_t kMaxEditableCandidates = 16;

    struct QueueNode {
        ComPtr<IUIAutomationElement> elem;
        int depth{0};
    };
    std::deque<QueueNode> queue;
    queue.push_back({root, 0});

    auto checkCloudAndLocalHints = [&](const std::wstring& lowerText) {
        if (lowerText.empty()) return;
        if (lowerText.find(L"我的云文档") != std::wstring::npos ||
            lowerText.find(L"wps云文档") != std::wstring::npos ||
            lowerText.find(L"wps cloud") != std::wstring::npos ||
            lowerText.find(L"团队文档") != std::wstring::npos ||
            lowerText.find(L"企业云盘") != std::wstring::npos) {
            result.hasCloudKeyword = true;
        }
        if (lowerText.find(L"此电脑") != std::wstring::npos ||
            lowerText.find(L"我的电脑") != std::wstring::npos ||
            lowerText.find(L"本地") != std::wstring::npos ||
            lowerText.find(L"this pc") != std::wstring::npos ||
            lowerText.find(L"computer") != std::wstring::npos ||
            lowerText.find(L"local") != std::wstring::npos ||
            lowerText.find(L"桌面") != std::wstring::npos ||
            lowerText.find(L"desktop") != std::wstring::npos) {
            result.hasLocalEntryKeyword = true;
        }
    };

    while (!queue.empty() && result.visitedNodes < kMaxVisitedNodes) {
        QueueNode current = std::move(queue.front());
        queue.pop_front();
        if (!current.elem || current.depth >= kMaxWalkDepth) continue;

        ComPtr<IUIAutomationElement> child;
        if (FAILED(controlWalker->GetFirstChildElement(current.elem.Get(), &child)) || !child) {
            continue;
        }

        while (child && result.visitedNodes < kMaxVisitedNodes) {
            ++result.visitedNodes;
            CONTROLTYPEID ct = 0;
            const bool gotType = SUCCEEDED(child->get_CurrentControlType(&ct));

            if (gotType && (ct == UIA_ListControlTypeId || ct == UIA_TreeControlTypeId ||
                            ct == UIA_DataGridControlTypeId || ct == UIA_TableControlTypeId)) {
                result.hasFileListOrTree = true;
                // 严格剪枝：绝不深入文件列表或目录树，避免万级文件目录卡顿
                ComPtr<IUIAutomationElement> nextSibling;
                if (FAILED(controlWalker->GetNextSiblingElement(child.Get(), &nextSibling))) break;
                child = std::move(nextSibling);
                continue;
            }

            if (gotType && isHeavyPrunedUiaControlType(ct)) {
                ComPtr<IUIAutomationElement> nextSibling;
                if (FAILED(controlWalker->GetNextSiblingElement(child.Get(), &nextSibling))) break;
                child = std::move(nextSibling);
                continue;
            }

            BOOL isEnabled = FALSE;
            BOOL isOffscreen = TRUE;
            child->get_CurrentIsEnabled(&isEnabled);
            child->get_CurrentIsOffscreen(&isOffscreen);

            if (isEnabled && !isOffscreen) {
                if (gotType && ct == UIA_ButtonControlTypeId) {
                    result.hasButton = true;
                    if (result.detectedMode == DialogMode::Unknown) {
                        const std::wstring btnNorm = normalizeDialogUiLabel(
                            fetchUiaBstr([&](BSTR* p) { return child->get_CurrentName(p); }));
                        if (btnNorm == L"保存" || btnNorm == L"儲存" || btnNorm == L"save" ||
                            btnNorm == L"导出" || btnNorm == L"export") {
                            result.detectedMode = DialogMode::SaveFile;
                        } else if (btnNorm == L"打开" || btnNorm == L"開啟" || btnNorm == L"open" ||
                                   btnNorm == L"插入" || btnNorm == L"insert") {
                            result.detectedMode = DialogMode::OpenFile;
                        } else if (btnNorm == L"选择文件夹" || btnNorm == L"select folder") {
                            result.detectedMode = DialogMode::PickFolder;
                        }
                    }
                } else if (gotType && ct == UIA_ComboBoxControlTypeId) {
                    result.hasComboBox = true;
                } else if (gotType && ct == UIA_EditControlTypeId && result.edits.size() < kMaxEditableCandidates) {
                    ComPtr<IUIAutomationValuePattern> vp;
                    if (SUCCEEDED(child->GetCurrentPatternAs(UIA_ValuePatternId, IID_PPV_ARGS(&vp))) && vp) {
                        BOOL isReadOnly = TRUE;
                        vp->get_CurrentIsReadOnly(&isReadOnly);
                        if (!isReadOnly) {
                            NonStandardUiaEditItem item{};
                            item.element = child;
                            item.valuePattern = vp;
                            item.candidate.index = static_cast<int>(result.edits.size());
                            item.candidate.currentValue =
                                fetchUiaBstr([&](BSTR* p) { return vp->get_CurrentValue(p); });
                            item.candidate.name =
                                fetchUiaBstr([&](BSTR* p) { return child->get_CurrentName(p); });
                            item.candidate.automationId =
                                fetchUiaBstr([&](BSTR* p) { return child->get_CurrentAutomationId(p); });
                            item.candidate.helpText =
                                fetchUiaBstr([&](BSTR* p) { return child->get_CurrentHelpText(p); });
                            item.candidate.className =
                                fetchUiaBstr([&](BSTR* p) { return child->get_CurrentClassName(p); });

                            if (item.candidate.name.empty()) {
                                ComPtr<IUIAutomationElement> labelElem;
                                if (SUCCEEDED(child->get_CurrentLabeledBy(&labelElem)) && labelElem) {
                                    item.candidate.name =
                                        fetchUiaBstr([&](BSTR* p) { return labelElem->get_CurrentName(p); });
                                }
                            }
                            if (current.elem) {
                                CONTROLTYPEID pType = 0;
                                if (SUCCEEDED(current.elem->get_CurrentControlType(&pType)) &&
                                    pType == UIA_ComboBoxControlTypeId) {
                                    if (item.candidate.name.empty()) {
                                        item.candidate.name =
                                            fetchUiaBstr([&](BSTR* p) { return current.elem->get_CurrentName(p); });
                                    }
                                    if (item.candidate.automationId.empty()) {
                                        item.candidate.automationId =
                                            fetchUiaBstr([&](BSTR* p) { return current.elem->get_CurrentAutomationId(p); });
                                    }
                                }
                            }

                            BOOL focused = FALSE;
                            if (SUCCEEDED(child->get_CurrentHasKeyboardFocus(&focused))) {
                                item.candidate.hasKeyboardFocus = (focused != FALSE);
                            }

                            RECT elemRect{};
                            if (hasDlgRect && SUCCEEDED(child->get_CurrentBoundingRectangle(&elemRect)) &&
                                elemRect.right > elemRect.left && elemRect.bottom > elemRect.top) {
                                const float cx = static_cast<float>(elemRect.left + elemRect.right) * 0.5f;
                                const float cy = static_cast<float>(elemRect.top + elemRect.bottom) * 0.5f;
                                item.candidate.relCenterX = (cx - static_cast<float>(dlgRect.left)) / dlgW;
                                item.candidate.relCenterY = (cy - static_cast<float>(dlgRect.top)) / dlgH;
                                item.candidate.relWidth = static_cast<float>(elemRect.right - elemRect.left) / dlgW;
                            }

                            if (looksLikeLocalOrUncPathText(item.candidate.currentValue)) {
                                result.hasLocalPathIndicator = true;
                                if (result.extractedLocalFolder.empty()) {
                                    const std::wstring dir =
                                        extractLocalDirPathFromNonStandardText(item.candidate.currentValue);
                                    if (!dir.empty() && isLocalDirectoryQuickCheckW(dir)) {
                                        result.extractedLocalFolder = dir;
                                    }
                                }
                            }
                            result.edits.push_back(std::move(item));
                        }
                    }
                }

                // 探测顶部非搜索面包屑/地址容器与本地/云端文本线索
                if (gotType &&
                    (ct == UIA_ToolBarControlTypeId || ct == UIA_PaneControlTypeId ||
                     ct == UIA_GroupControlTypeId || ct == UIA_CustomControlTypeId ||
                     ct == UIA_TextControlTypeId || ct == UIA_TabItemControlTypeId)) {
                    RECT rc{};
                    const bool hasRc = hasDlgRect &&
                                       SUCCEEDED(child->get_CurrentBoundingRectangle(&rc)) &&
                                       rc.right > rc.left && rc.bottom > rc.top;
                    const float relY = hasRc
                        ? (static_cast<float>(rc.top + rc.bottom) * 0.5f - static_cast<float>(dlgRect.top)) / dlgH
                        : -1.0f;
                    const float relX = hasRc
                        ? (static_cast<float>(rc.left + rc.right) * 0.5f - static_cast<float>(dlgRect.left)) / dlgW
                        : -1.0f;
                    const float relW = hasRc
                        ? static_cast<float>(rc.right - rc.left) / dlgW
                        : 0.0f;

                    if (hasRc && relY >= 0.0f && relY < 0.42f) {
                        const std::wstring rawName =
                            fetchUiaBstr([&](BSTR* p) { return child->get_CurrentName(p); });
                        const std::wstring rawAid =
                            fetchUiaBstr([&](BSTR* p) { return child->get_CurrentAutomationId(p); });
                        const std::wstring meta = toLowerAsciiW(rawName) + L" " + toLowerAsciiW(rawAid);
                        checkCloudAndLocalHints(meta);

                        const std::wstring dirFromName = extractLocalDirPathFromNonStandardText(rawName);
                        if (!dirFromName.empty()) {
                            result.hasLocalPathIndicator = true;
                            if (result.extractedLocalFolder.empty() && isLocalDirectoryQuickCheckW(dirFromName)) {
                                result.extractedLocalFolder = dirFromName;
                            }
                        }

                        if (!result.hasBreadcrumbAddressContainer &&
                            ct != UIA_TextControlTypeId && ct != UIA_TabItemControlTypeId &&
                            relY < 0.36f && relX <= 0.72f && relW >= 0.18f) {
                            const bool isSearch =
                                meta.find(L"search") != std::wstring::npos ||
                                meta.find(L"搜索") != std::wstring::npos ||
                                meta.find(L"查找") != std::wstring::npos;
                            const bool isAddrContainer =
                                !dirFromName.empty() ||
                                meta.find(L"address") != std::wstring::npos ||
                                meta.find(L"breadcrumb") != std::wstring::npos ||
                                meta.find(L"path") != std::wstring::npos ||
                                meta.find(L"location") != std::wstring::npos ||
                                meta.find(L"地址") != std::wstring::npos ||
                                meta.find(L"路径") != std::wstring::npos;
                            if (!isSearch && isAddrContainer) {
                                result.hasBreadcrumbAddressContainer = true;
                                result.breadcrumbRect = rc;
                                result.breadcrumbElement = child;
                            }
                        }
                    }
                }

                // 仅将非叶子容器入队下一层 BFS
                if (gotType &&
                    ct != UIA_ButtonControlTypeId &&
                    ct != UIA_EditControlTypeId &&
                    ct != UIA_TextControlTypeId &&
                    ct != UIA_ImageControlTypeId &&
                    ct != UIA_CheckBoxControlTypeId &&
                    ct != UIA_RadioButtonControlTypeId &&
                    current.depth + 1 < kMaxWalkDepth) {
                    queue.push_back({child, current.depth + 1});
                }
            }

            ComPtr<IUIAutomationElement> nextSibling;
            if (FAILED(controlWalker->GetNextSiblingElement(child.Get(), &nextSibling))) {
                break;
            }
            child = std::move(nextSibling);
        }
    }

    std::vector<NonStandardEditCandidate> cands;
    cands.reserve(result.edits.size());
    for (const auto& it : result.edits) {
        cands.push_back(it.candidate);
    }
    result.bestEdit = selectBestNonStandardEditCandidate(kind, cands);

    // 优先使用已选中顶部地址栏中的有效本地目录作为当前目录
    if (result.bestEdit.role == NonStandardEditRole::AddressBar &&
        result.bestEdit.index >= 0 &&
        static_cast<size_t>(result.bestEdit.index) < result.edits.size()) {
        const std::wstring dir = extractLocalDirPathFromNonStandardText(
            result.edits[static_cast<size_t>(result.bestEdit.index)].candidate.currentValue);
        if (!dir.empty() && isLocalDirectoryQuickCheckW(dir)) {
            result.extractedLocalFolder = dir;
            result.hasLocalPathIndicator = true;
        }
    }

    (void)isWpsOffice;
    return result;
}

struct ScopedUiaMtaSession {
    HRESULT comHr{E_UNEXPECTED};
    Microsoft::WRL::ComPtr<IUIAutomation> uia;

    ScopedUiaMtaSession() noexcept {
        comHr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        if (SUCCEEDED(comHr) || comHr == RPC_E_CHANGED_MODE) {
            if (FAILED(CoCreateInstance(CLSID_CUIAutomation, nullptr, CLSCTX_INPROC_SERVER,
                                        IID_PPV_ARGS(&uia)))) {
                uia.Reset();
            }
        }
    }
    ~ScopedUiaMtaSession() noexcept {
        uia.Reset();
        if (SUCCEEDED(comHr)) {
            CoUninitialize();
        }
    }
};

inline bool tryActivateWpsBreadcrumbToAddressBar(
    IUIAutomation* uia,
    IUIAutomationElement* root,
    HWND dialogHwnd,
    NonStandardDialogKind kind,
    bool isWpsOffice,
    NonStandardUiaScanResult& scan,
    uint64_t navEpoch,
    const std::function<bool(uint32_t, uint64_t)>& waitMsFn) {
    if (!scan.hasBreadcrumbAddressContainer || !IsWindow(dialogHwnd)) {
        return false;
    }

    HWND clickTargetHwnd = dialogHwnd;
    if (scan.breadcrumbElement) {
        UIA_HWND bcNative = nullptr;
        if (SUCCEEDED(scan.breadcrumbElement->get_CurrentNativeWindowHandle(&bcNative)) && bcNative) {
            HWND bcHwnd = reinterpret_cast<HWND>(bcNative);
            if (IsWindow(bcHwnd)) {
                clickTargetHwnd = bcHwnd;
            }
        }
    }

    const LONG width = scan.breadcrumbRect.right - scan.breadcrumbRect.left;
    const LONG clickY = (scan.breadcrumbRect.top + scan.breadcrumbRect.bottom) / 2;
    const LONG candidateScreenXs[2] = {
        (std::max)(scan.breadcrumbRect.left + 2, scan.breadcrumbRect.right - 10),
        (width > 120) ? (scan.breadcrumbRect.right - 28) : (scan.breadcrumbRect.left + width / 2)
    };

    for (LONG screenX : candidateScreenXs) {
        POINT ptClient{screenX, clickY};
        if (!ScreenToClient(clickTargetHwnd, &ptClient)) continue;
        const LPARAM lp = MAKELPARAM(ptClient.x, ptClient.y);
        PostMessageW(clickTargetHwnd, WM_LBUTTONDOWN, MK_LBUTTON, lp);
        PostMessageW(clickTargetHwnd, WM_LBUTTONUP, 0, lp);
        if (waitMsFn && !waitMsFn(65, navEpoch)) {
            return false;
        }
        if (!IsWindow(dialogHwnd)) return false;

        auto refreshed = scanNonStandardDialogBounded(uia, root, dialogHwnd, kind, isWpsOffice);
        if (refreshed.bestEdit.role == NonStandardEditRole::AddressBar &&
            refreshed.bestEdit.index >= 0 &&
            static_cast<size_t>(refreshed.bestEdit.index) < refreshed.edits.size()) {
            scan = std::move(refreshed);
            return true;
        }
    }
    return false;
}

inline HWND resolveNonStandardKeyTarget(HWND dialogHwnd, IUIAutomationElement* editElem) noexcept {
    if (editElem) {
        UIA_HWND nativeEditHandle = nullptr;
        if (SUCCEEDED(editElem->get_CurrentNativeWindowHandle(&nativeEditHandle)) && nativeEditHandle) {
            HWND candidateHwnd = reinterpret_cast<HWND>(nativeEditHandle);
            if (IsWindow(candidateHwnd)) {
                return candidateHwnd;
            }
        }
    }
    return dialogHwnd;
}

inline void postDirectedEnterKey(HWND targetHwnd, bool includeChar = false) noexcept {
    if (!targetHwnd || !IsWindow(targetHwnd)) return;
    const LPARAM keyDown = 1 | (static_cast<LPARAM>(MapVirtualKeyW(VK_RETURN, MAPVK_VK_TO_VSC)) << 16);
    const LPARAM keyUp = keyDown | (static_cast<LPARAM>(1) << 30) | (static_cast<LPARAM>(1) << 31);
    PostMessageW(targetHwnd, WM_KEYDOWN, VK_RETURN, keyDown);
    if (includeChar) {
        PostMessageW(targetHwnd, WM_CHAR, VK_RETURN, keyDown);
    }
    PostMessageW(targetHwnd, WM_KEYUP, VK_RETURN, keyUp);
}

inline bool navigateNonStandardDialogUia(
    HWND dialogHwnd,
    NonStandardDialogKind kind,
    const std::wstring& wPath,
    uint64_t navEpoch,
    const std::function<bool(uint32_t, uint64_t)>& waitMsFn,
    const std::wstring& fillFileNameAfterNav = {},
    bool confirmAfterFillFileName = false) {
    using Microsoft::WRL::ComPtr;
    if (!dialogHwnd || !IsWindow(dialogHwnd) || kind == NonStandardDialogKind::None || wPath.empty()) {
        return false;
    }

    ScopedUiaMtaSession session;
    if (!session.uia) return false;

    ComPtr<IUIAutomationElement> root;
    if (FAILED(session.uia->ElementFromHandle(dialogHwnd, &root)) || !root) {
        return false;
    }

    const std::wstring procW = tools3000::core::WinUtils::utf8ToWstring(
        tools3000::core::WinUtils::getProcessNameFromWindow(dialogHwnd));
    const bool isWpsOffice = isWpsOfficeProcessName(procW);

    auto scan = scanNonStandardDialogBounded(session.uia.Get(), root.Get(), dialogHwnd, kind, isWpsOffice);
    if (!scan.hasButton || !scan.hasFileListOrTree) {
        return false;
    }

    // WPS 定制 Qt 另存为窗：顶部地址栏处于折叠面包屑态时，优先定向点击展开为可编辑地址栏（零触碰底部文件名）
    if (kind == NonStandardDialogKind::QtFileDialog &&
        isWpsOffice &&
        scan.bestEdit.role != NonStandardEditRole::AddressBar &&
        scan.hasBreadcrumbAddressContainer) {
        tryActivateWpsBreadcrumbToAddressBar(
            session.uia.Get(), root.Get(), dialogHwnd, kind, isWpsOffice, scan, navEpoch, waitMsFn);
    }

    if (scan.bestEdit.index < 0 || static_cast<size_t>(scan.bestEdit.index) >= scan.edits.size()) {
        LOG_WARN("DialogNavigator: non-standard dialog rejected navigation safely (no qualified address/filename edit; candidates={}, visited={})",
                 scan.edits.size(), scan.visitedNodes);
        return false;
    }

    auto& chosen = scan.edits[static_cast<size_t>(scan.bestEdit.index)];
    ComPtr<IUIAutomationElement> targetEdit = chosen.element;
    ComPtr<IUIAutomationValuePattern> targetValuePat = chosen.valuePattern;
    const std::wstring savedOriginalText = chosen.candidate.currentValue;
    const bool isFileNameRole = (scan.bestEdit.role == NonStandardEditRole::FileNameEdit);

    std::wstring navigateValue = wPath;
    if (kind == NonStandardDialogKind::QtFileDialog && isFileNameRole &&
        !navigateValue.empty() && navigateValue.back() != L'\\') {
        navigateValue.push_back(L'\\');
    }

    targetEdit->SetFocus();
    BSTR bstrPath = SysAllocString(navigateValue.c_str());
    if (!bstrPath) return false;
    const HRESULT hrSet = targetValuePat->SetValue(bstrPath);
    SysFreeString(bstrPath);
    if (FAILED(hrSet)) {
        return false;
    }

    HWND keyTargetHwnd = resolveNonStandardKeyTarget(dialogHwnd, targetEdit.Get());
    postDirectedEnterKey(keyTargetHwnd, false);

    // 仅当通过底部文件名框跳转目录时，轮询确认目录切换被消费后无损恢复原文件名（或填入目标文件名）
    if (kind == NonStandardDialogKind::QtFileDialog && isFileNameRole) {
        bool consumed = false;
        for (int step = 0; step < 10; ++step) {
            if (waitMsFn && !waitMsFn(25, navEpoch)) {
                return false;
            }
            if (!IsWindow(dialogHwnd)) {
                return false;
            }
            const std::wstring curVal =
                fetchUiaBstr([&](BSTR* p) { return targetValuePat->get_CurrentValue(p); });
            if (_wcsicmp(curVal.c_str(), navigateValue.c_str()) != 0) {
                consumed = true;
                break;
            }
            if (step == 4) {
                postDirectedEnterKey(keyTargetHwnd, true);
            }
        }
        if (consumed && waitMsFn) {
            (void)waitMsFn(30, navEpoch);
        }

        const bool shouldRestoreOriginal =
            fillFileNameAfterNav.empty() &&
            !savedOriginalText.empty() &&
            savedOriginalText.find(L'\\') == std::wstring::npos &&
            savedOriginalText.find(L'/') == std::wstring::npos;
        if (shouldRestoreOriginal && IsWindow(dialogHwnd)) {
            BSTR bstrOrig = SysAllocString(savedOriginalText.c_str());
            if (bstrOrig) {
                targetValuePat->SetValue(bstrOrig);
                SysFreeString(bstrOrig);
            }
        }
    }

    // OpenFile 内嵌搜索选中具体文件时：父目录导航完成后将文件名填入底部文件名框（仅 Shift+Enter 才自动确认）
    if (!fillFileNameAfterNav.empty() && IsWindow(dialogHwnd)) {
        if (!isFileNameRole && waitMsFn) {
            (void)waitMsFn(80, navEpoch);
        }
        if (IsWindow(dialogHwnd)) {
            auto postScan = scanNonStandardDialogBounded(
                session.uia.Get(), root.Get(), dialogHwnd, kind, isWpsOffice);
            int fileEditIdx = -1;
            int bestScore = -10000;
            for (const auto& item : postScan.edits) {
                if (isLikelySearchOrFilterEdit(item.candidate)) continue;
                const std::wstring meta = toLowerAsciiW(item.candidate.name) + L" " +
                                          toLowerAsciiW(item.candidate.automationId) + L" " +
                                          toLowerAsciiW(item.candidate.helpText);
                const bool isFn =
                    meta.find(L"filename") != std::wstring::npos ||
                    meta.find(L"file name") != std::wstring::npos ||
                    meta.find(L"文件名") != std::wstring::npos;
                int sc = 0;
                if (isFn) sc += 100;
                if (item.candidate.relCenterY >= 0.55f) sc += 70;
                if (sc > bestScore) {
                    bestScore = sc;
                    fileEditIdx = item.candidate.index;
                }
            }
            if (fileEditIdx >= 0 && static_cast<size_t>(fileEditIdx) < postScan.edits.size() && bestScore >= 60) {
                auto& fnItem = postScan.edits[static_cast<size_t>(fileEditIdx)];
                fnItem.element->SetFocus();
                BSTR bstrFile = SysAllocString(fillFileNameAfterNav.c_str());
                if (bstrFile) {
                    const HRESULT hrFill = fnItem.valuePattern->SetValue(bstrFile);
                    SysFreeString(bstrFile);
                    if (SUCCEEDED(hrFill) && confirmAfterFillFileName) {
                        if (!waitMsFn || waitMsFn(30, navEpoch)) {
                            HWND fnKeyTarget = resolveNonStandardKeyTarget(dialogHwnd, fnItem.element.Get());
                            postDirectedEnterKey(fnKeyTarget, false);
                        }
                    }
                }
            }
        }
    }

    LOG_INFO("DialogNavigator: non-standard dialog navigated safely (kind={}, role={}, candidates={}, visited={}, score={}): path={}",
             static_cast<int>(kind),
             static_cast<int>(scan.bestEdit.role),
             scan.edits.size(),
             scan.visitedNodes,
             scan.bestEdit.score,
             tools3000::core::WinUtils::wstringToUtf8(wPath));
    return true;
}

}  // namespace tools3000::dialog::detail
