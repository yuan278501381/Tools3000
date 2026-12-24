#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SelectionTranslatePolicy.h — 划词自动翻译浮标四层零剪贴板污染真实选区门控策略 (SSOT)
//
// 职责 (SRP / 零 Win32 API 副作用 / 100% 离线可单测):
//   1. L1 非客户区 (WM_NCHITTEST) 与文件管理器/文件列表/树控件语义预过滤
//      （仅放行 Edit/RichEdit 重命名或地址栏且存在确认非空选区的情况）；
//   2. L2 零剪贴板污染真实选区裁决（原生 Edit EM_GETSEL + UIA TextPattern/TextPattern2，
//      精确区分 SupportedWithNonEmptySelection / SupportedButEmpty / Unavailable）；
//   3. L3 无 TextPattern 时的保守光标与轨迹启发式门控（I-Beam 强校验、
//      垂直滚动条/列表拖拽剔除、跨大半屏窗口/画布拖拽剔除、文本语义 ControlType 校验）；
//   4. L4 延迟确认上下文漂移守卫（前后台窗口切换或目录导航标题变化立即取消残影）。
//
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_SELECTIONTRANSLATEPOLICY_H
#define TOOLS3000_UI_SELECTIONTRANSLATEPOLICY_H

#include <array>
#include <cstdint>
#include <string_view>

namespace tools3000::ui {

enum class TextSelectionProbeState : uint8_t {
    /// 明确支持文本选区语义（EM_GETSEL 或 UIA TextPattern / TextPattern2），且选区包含有效非空白文本
    SupportedWithNonEmptySelection = 0,
    /// 明确支持文本选区语义，但当前选区为空、仅含空白或仅含图片/对象占位符 (U+FFFC)
    SupportedButEmpty = 1,
    /// 目标控件未暴露原生 Edit 或 UIA TextPattern，需交由 L3 保守光标与轨迹启发式把关
    Unavailable = 2,
};

enum class SelectionTriggerKind : uint8_t {
    Drag = 0,
    DoubleClick = 1,
};

enum class SelectionGateRejectReason : uint8_t {
    Allowed = 0,
    NonClientArea = 1,
    FileManagerNonEditSurface = 2,
    NativeEditEmptySelection = 3,
    TextPatternEmptySelection = 4,
    DoubleClickWithoutIBeam = 5,
    DragVerticalScrollbarOrList = 6,
    DragExcessiveSpan = 7,
    DragWithoutTextCue = 8,
    ContextDrifted = 9,
    InvalidGesture = 10,
};

struct SelectionContextSnapshot {
    uint64_t foregroundHwndToken = 0;
    uint64_t titleHash = 0;
    uint64_t focusHwndToken = 0;
};

struct SelectionGateDecision {
    bool allow = false;
    SelectionGateRejectReason reason = SelectionGateRejectReason::InvalidGesture;
};

struct SelectionGateInput {
    SelectionTriggerKind triggerKind = SelectionTriggerKind::Drag;
    int32_t dragDx = 0;
    int32_t dragDy = 0;
    int32_t monitorWidthPx = 1920;
    int32_t monitorHeightPx = 1080;

    // L1: WM_NCHITTEST 与窗口/控件类名
    bool hasNcHitTest = false;
    int32_t ncHitTestCode = 1;  // HTCLIENT
    std::wstring_view rootWindowClass;
    std::wstring_view pointWindowClass;
    std::wstring_view focusControlClass;

    // L2: 原生 Edit/RichEdit 选区探针 + UIA TextPattern/TextPattern2 探针
    bool isNativeEditControl = false;
    bool nativeEditProbeSucceeded = false;
    bool nativeEditHasSelection = false;
    TextSelectionProbeState textProbeState = TextSelectionProbeState::Unavailable;

    // L3: 光标与 UIA ControlType 线索（TextPattern Unavailable 时启用）
    bool isIBeamCursor = false;
    bool isArrowOrHandCursor = false;
    long uiaControlTypeId = 0;
    bool uiaHitNonTextInteractiveControl = false;
};

struct SelectionTranslatePolicy final {
    // 时序与超时常量
    static constexpr uint32_t kConfirmDelayMs = 110u;
    static constexpr uint32_t kWin32ProbeTimeoutMs = 40u;
    static constexpr uint32_t kUiaProbeTimeoutMs = 120u;

    // L3 轨迹过滤常量
    static constexpr int32_t kVerticalScrollDragMaxDxPx = 6;
    static constexpr int32_t kVerticalScrollDragMinDyPx = 40;
    static constexpr int32_t kExcessiveDragScreenPercent = 65;
    static constexpr int32_t kMinMonitorExtentPx = 640;

    // Win32 WM_NCHITTEST 标准常量镜像（零 <windows.h> 耦合，ABI 100% 对齐）
    static constexpr int32_t kHtError = -2;
    static constexpr int32_t kHtTransparent = -1;
    static constexpr int32_t kHtNowhere = 0;
    static constexpr int32_t kHtClient = 1;
    static constexpr int32_t kHtCaption = 2;
    static constexpr int32_t kHtSysMenu = 3;
    static constexpr int32_t kHtGrowBox = 4;
    static constexpr int32_t kHtMenu = 5;
    static constexpr int32_t kHtHScroll = 6;
    static constexpr int32_t kHtVScroll = 7;
    static constexpr int32_t kHtMinButton = 8;
    static constexpr int32_t kHtMaxButton = 9;
    static constexpr int32_t kHtLeft = 10;
    static constexpr int32_t kHtRight = 11;
    static constexpr int32_t kHtTop = 12;
    static constexpr int32_t kHtTopLeft = 13;
    static constexpr int32_t kHtTopRight = 14;
    static constexpr int32_t kHtBottom = 15;
    static constexpr int32_t kHtBottomLeft = 16;
    static constexpr int32_t kHtBottomRight = 17;
    static constexpr int32_t kHtBorder = 18;
    static constexpr int32_t kHtClose = 20;
    static constexpr int32_t kHtHelp = 21;

    // UIA ControlTypeId 标准常量镜像（与 UIAutomationClient.h 100% 对齐）
    static constexpr long kUiaButtonControlTypeId = 50000L;
    static constexpr long kUiaCheckBoxControlTypeId = 50002L;
    static constexpr long kUiaEditControlTypeId = 50004L;
    static constexpr long kUiaImageControlTypeId = 50006L;
    static constexpr long kUiaListItemControlTypeId = 50007L;
    static constexpr long kUiaListControlTypeId = 50008L;
    static constexpr long kUiaMenuControlTypeId = 50009L;
    static constexpr long kUiaMenuBarControlTypeId = 50010L;
    static constexpr long kUiaMenuItemControlTypeId = 50011L;
    static constexpr long kUiaRadioButtonControlTypeId = 50013L;
    static constexpr long kUiaScrollBarControlTypeId = 50014L;
    static constexpr long kUiaSliderControlTypeId = 50015L;
    static constexpr long kUiaTabControlTypeId = 50018L;
    static constexpr long kUiaTabItemControlTypeId = 50019L;
    static constexpr long kUiaTextControlTypeId = 50020L;
    static constexpr long kUiaToolBarControlTypeId = 50021L;
    static constexpr long kUiaTreeControlTypeId = 50023L;
    static constexpr long kUiaTreeItemControlTypeId = 50024L;
    static constexpr long kUiaThumbControlTypeId = 50027L;
    static constexpr long kUiaDataGridControlTypeId = 50028L;
    static constexpr long kUiaDataItemControlTypeId = 50029L;
    static constexpr long kUiaDocumentControlTypeId = 50030L;
    static constexpr long kUiaSplitButtonControlTypeId = 50031L;
    static constexpr long kUiaWindowControlTypeId = 50032L;
    static constexpr long kUiaHeaderControlTypeId = 50034L;
    static constexpr long kUiaHeaderItemControlTypeId = 50035L;
    static constexpr long kUiaTitleBarControlTypeId = 50037L;

    static constexpr wchar_t toLowerAscii(wchar_t ch) noexcept {
        return (ch >= L'A' && ch <= L'Z') ? static_cast<wchar_t>(ch - L'A' + L'a') : ch;
    }

    static constexpr bool equalsIgnoreCaseAscii(
        std::wstring_view a,
        std::wstring_view b) noexcept {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            if (toLowerAscii(a[i]) != toLowerAscii(b[i])) return false;
        }
        return true;
    }

    static constexpr bool containsIgnoreCaseAscii(
        std::wstring_view haystack,
        std::wstring_view needle) noexcept {
        if (needle.empty()) return true;
        if (needle.size() > haystack.size()) return false;
        for (size_t i = 0; i + needle.size() <= haystack.size(); ++i) {
            bool matched = true;
            for (size_t j = 0; j < needle.size(); ++j) {
                if (toLowerAscii(haystack[i + j]) != toLowerAscii(needle[j])) {
                    matched = false;
                    break;
                }
            }
            if (matched) return true;
        }
        return false;
    }

    /// L1-a: 判定 WM_NCHITTEST 返回值是否属于非客户区（标题栏/边框/滚动条/系统按钮/菜单等）
    static constexpr bool isNonClientHitTest(int32_t hitCode) noexcept {
        if (hitCode == kHtClient || hitCode == kHtTransparent) {
            return false;
        }
        return true;
    }

    /// 识别原生 Win32 Edit / RichEdit 控件类名（含 Win11 RichEditD2DPT）
    static constexpr bool isNativeEditClassName(std::wstring_view className) noexcept {
        if (className.empty()) return false;
        if (equalsIgnoreCaseAscii(className, L"Edit") ||
            equalsIgnoreCaseAscii(className, L"RichEdit")) {
            return true;
        }
        return containsIgnoreCaseAscii(className, L"richedit");
    }

    /// 识别经典 EM_GETSEL 权威响应的 Edit / RichEdit 控件（排除 DirectWrite RichEditD2DPT 以允许 UIA 复核）
    static constexpr bool isClassicNativeEditClassName(std::wstring_view className) noexcept {
        return isNativeEditClassName(className) &&
               !equalsIgnoreCaseAscii(className, L"RichEditD2DPT");
    }

    /// L1-b: 识别文件管理器顶层窗口与通用文件对话框容器类名
    static constexpr bool isFileManagerContainerClass(std::wstring_view className) noexcept {
        if (className.empty()) return false;
        constexpr std::array<std::wstring_view, 7> kContainerClasses = {
            L"CabinetWClass",
            L"ExploreWClass",
            L"#32770",
            L"Progman",
            L"WorkerW",
            L"dopus.lister",
            L"TTOTAL_CMD",
        };
        for (const auto candidate : kContainerClasses) {
            if (equalsIgnoreCaseAscii(className, candidate)) {
                return true;
            }
        }
        return false;
    }

    /// L1-b: 识别文件列表、目录树与 Explorer 视图控件类名
    static constexpr bool isFileListControlClass(std::wstring_view className) noexcept {
        if (className.empty()) return false;
        constexpr std::array<std::wstring_view, 10> kListControlClasses = {
            L"DirectUIHWND",
            L"SysListView32",
            L"SysTreeView32",
            L"ShellTabWindowClass",
            L"ItemsView",
            L"SHELLDLL_DefView",
            L"UIItemsView",
            L"DUIViewWndClassName",
            L"DUIListView",
            L"FolderView",
        };
        for (const auto candidate : kListControlClasses) {
            if (equalsIgnoreCaseAscii(className, candidate)) {
                return true;
            }
        }
        return false;
    }

    /// L3: 判断 UIA ControlTypeId 是否属于具备文本划词语义的控件
    static constexpr bool isTextSemanticControlType(long controlTypeId) noexcept {
        return controlTypeId == kUiaTextControlTypeId ||
               controlTypeId == kUiaDocumentControlTypeId ||
               controlTypeId == kUiaEditControlTypeId;
    }

    /// L2/L3: 判断 UIA ControlTypeId 是否属于明确的非文本交互/列表/图像控件
    static constexpr bool isNonTextInteractiveControlType(long controlTypeId) noexcept {
        switch (controlTypeId) {
            case kUiaButtonControlTypeId:
            case kUiaCheckBoxControlTypeId:
            case kUiaImageControlTypeId:
            case kUiaListItemControlTypeId:
            case kUiaListControlTypeId:
            case kUiaMenuControlTypeId:
            case kUiaMenuBarControlTypeId:
            case kUiaMenuItemControlTypeId:
            case kUiaRadioButtonControlTypeId:
            case kUiaScrollBarControlTypeId:
            case kUiaSliderControlTypeId:
            case kUiaTabControlTypeId:
            case kUiaTabItemControlTypeId:
            case kUiaToolBarControlTypeId:
            case kUiaTreeControlTypeId:
            case kUiaTreeItemControlTypeId:
            case kUiaThumbControlTypeId:
            case kUiaDataGridControlTypeId:
            case kUiaDataItemControlTypeId:
            case kUiaSplitButtonControlTypeId:
            case kUiaHeaderControlTypeId:
            case kUiaHeaderItemControlTypeId:
            case kUiaTitleBarControlTypeId:
                return true;
            default:
                return false;
        }
    }

    /// L2: 校验选区文本是否包含至少 1 个真实可见字符（剔除空白、零宽字符与 U+FFFC 图片占位符）
    static constexpr bool hasMeaningfulSelectionText(std::wstring_view text) noexcept {
        for (const wchar_t raw : text) {
            const uint16_t cp = static_cast<uint16_t>(raw);
            if (cp <= 0x0020u) continue;
            if (cp == 0x007Fu || cp == 0x00A0u || cp == 0x1680u || cp == 0x3000u) continue;
            if (cp >= 0x2000u && cp <= 0x200Fu) continue;  // 各类空白与零宽字符 (含 ZWSP/ZWNJ/ZWJ)
            if (cp >= 0x2028u && cp <= 0x202Fu) continue;  // 行/段分隔与方向控制字符
            if (cp == 0x2060u || cp == 0xFEFFu) continue;  // Word Joiner / BOM
            if (cp == 0xFFFCu) continue;                   // Object Replacement Character (嵌入图片占位符)
            return true;
        }
        return false;
    }

    /// L4: 计算窗口标题 FNV-1a 64-bit 稳定哈希，用于检测目录切换或页面跳转
    static constexpr uint64_t hashTitle(std::wstring_view title) noexcept {
        uint64_t h = 14695981039346656037ull;
        for (const wchar_t ch : title) {
            h ^= static_cast<uint64_t>(static_cast<uint16_t>(ch));
            h *= 1099511628211ull;
        }
        return h;
    }

    /// L4: 核对延迟确认前后的窗口上下文是否已漂移（新窗弹出、焦点切换、文件夹进入子目录导致标题变化）
    static constexpr bool hasContextDrifted(
        const SelectionContextSnapshot& before,
        const SelectionContextSnapshot& after) noexcept {
        if (before.foregroundHwndToken == 0u || after.foregroundHwndToken == 0u) {
            return true;
        }
        if (before.foregroundHwndToken != after.foregroundHwndToken) {
            return true;
        }
        if (before.titleHash != after.titleHash) {
            return true;
        }
        return false;
    }

    /// L3: 识别近乎纯垂直的滚动条/列表拖拽轨迹（|dx| < 6 && |dy| > 40）
    static constexpr bool isVerticalScrollbarLikeDrag(int32_t dx, int32_t dy) noexcept {
        const int64_t absDx = (dx < 0) ? -static_cast<int64_t>(dx) : static_cast<int64_t>(dx);
        const int64_t absDy = (dy < 0) ? -static_cast<int64_t>(dy) : static_cast<int64_t>(dy);
        return absDx < kVerticalScrollDragMaxDxPx && absDy > kVerticalScrollDragMinDyPx;
    }

    /// L3: 识别跨越大半屏的窗口/画布拖拽轨迹（水平或垂直跨度 >= 65% 显示器尺寸）
    static constexpr bool isExcessiveSpanDrag(
        int32_t dx,
        int32_t dy,
        int32_t monitorWidthPx,
        int32_t monitorHeightPx) noexcept {
        const int64_t absDx = (dx < 0) ? -static_cast<int64_t>(dx) : static_cast<int64_t>(dx);
        const int64_t absDy = (dy < 0) ? -static_cast<int64_t>(dy) : static_cast<int64_t>(dy);
        const int64_t safeW = (monitorWidthPx >= kMinMonitorExtentPx)
            ? static_cast<int64_t>(monitorWidthPx)
            : static_cast<int64_t>(kMinMonitorExtentPx);
        const int64_t safeH = (monitorHeightPx >= kMinMonitorExtentPx)
            ? static_cast<int64_t>(monitorHeightPx)
            : static_cast<int64_t>(kMinMonitorExtentPx);
        return (absDx * 100 >= safeW * kExcessiveDragScreenPercent) ||
               (absDy * 100 >= safeH * kExcessiveDragScreenPercent);
    }

    /// 纯英文 ASCII 拒绝原因标签（便于英文 LOG_DEBUG 观测，零未注册中文日志）
    static constexpr const char* rejectReasonName(SelectionGateRejectReason reason) noexcept {
        switch (reason) {
            case SelectionGateRejectReason::Allowed: return "allowed";
            case SelectionGateRejectReason::NonClientArea: return "non_client_area";
            case SelectionGateRejectReason::FileManagerNonEditSurface: return "file_manager_non_edit";
            case SelectionGateRejectReason::NativeEditEmptySelection: return "native_edit_empty";
            case SelectionGateRejectReason::TextPatternEmptySelection: return "text_pattern_empty";
            case SelectionGateRejectReason::DoubleClickWithoutIBeam: return "double_click_without_ibeam";
            case SelectionGateRejectReason::DragVerticalScrollbarOrList: return "drag_vertical_scrollbar";
            case SelectionGateRejectReason::DragExcessiveSpan: return "drag_excessive_span";
            case SelectionGateRejectReason::DragWithoutTextCue: return "drag_without_text_cue";
            case SelectionGateRejectReason::ContextDrifted: return "context_drifted";
            case SelectionGateRejectReason::InvalidGesture: return "invalid_gesture";
        }
        return "unknown";
    }

    /// 四层核心统一裁决引擎（L1 -> L2 -> L3，L4 由调用侧前置/后置核对 hasContextDrifted）
    static constexpr SelectionGateDecision evaluate(const SelectionGateInput& in) noexcept {
        // ── L1-a: 非客户区硬拦截（标题栏、边框、滚动条、系统按钮、菜单栏等） ──
        if (in.hasNcHitTest && isNonClientHitTest(in.ncHitTestCode)) {
            return {false, SelectionGateRejectReason::NonClientArea};
        }

        const bool isEditControl =
            in.isNativeEditControl ||
            isNativeEditClassName(in.focusControlClass) ||
            (in.uiaControlTypeId == kUiaEditControlTypeId);

        const bool hasConfirmedSelection =
            (in.nativeEditProbeSucceeded && in.nativeEditHasSelection) ||
            (in.textProbeState == TextSelectionProbeState::SupportedWithNonEmptySelection);

        // ── L1-b: 文件管理器 / 文件列表 / 目录树硬拦截（仅编辑框且存在非空选区时放行） ──
        const bool inFileManagerSurface =
            isFileManagerContainerClass(in.rootWindowClass) ||
            isFileListControlClass(in.pointWindowClass) ||
            isFileListControlClass(in.focusControlClass);

        if (inFileManagerSurface) {
            if (isEditControl && hasConfirmedSelection) {
                return {true, SelectionGateRejectReason::Allowed};
            }
            return {false, SelectionGateRejectReason::FileManagerNonEditSurface};
        }

        // ── L2-a: 原生 Edit / RichEdit 选区精确裁决 ──
        if (in.isNativeEditControl && in.nativeEditProbeSucceeded) {
            if (in.nativeEditHasSelection ||
                in.textProbeState == TextSelectionProbeState::SupportedWithNonEmptySelection) {
                return {true, SelectionGateRejectReason::Allowed};
            }
            return {false, SelectionGateRejectReason::NativeEditEmptySelection};
        }

        // ── L2-b: UIA TextPattern / TextPattern2 权威裁决 ──
        if (in.textProbeState == TextSelectionProbeState::SupportedWithNonEmptySelection) {
            return {true, SelectionGateRejectReason::Allowed};
        }
        if (in.textProbeState == TextSelectionProbeState::SupportedButEmpty) {
            return {false, SelectionGateRejectReason::TextPatternEmptySelection};
        }

        // ── L3: TextPattern Unavailable 时的保守光标与轨迹门控 ──
        if (in.triggerKind == SelectionTriggerKind::DoubleClick) {
            if (in.isIBeamCursor && !in.uiaHitNonTextInteractiveControl) {
                return {true, SelectionGateRejectReason::Allowed};
            }
            return {false, SelectionGateRejectReason::DoubleClickWithoutIBeam};
        }

        // 拖选轨迹门控
        if (isVerticalScrollbarLikeDrag(in.dragDx, in.dragDy)) {
            return {false, SelectionGateRejectReason::DragVerticalScrollbarOrList};
        }
        if (isExcessiveSpanDrag(in.dragDx, in.dragDy, in.monitorWidthPx, in.monitorHeightPx)) {
            return {false, SelectionGateRejectReason::DragExcessiveSpan};
        }
        if (!in.uiaHitNonTextInteractiveControl &&
            (in.isIBeamCursor || isTextSemanticControlType(in.uiaControlTypeId))) {
            return {true, SelectionGateRejectReason::Allowed};
        }
        return {false, SelectionGateRejectReason::DragWithoutTextCue};
    }
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_SELECTIONTRANSLATEPOLICY_H
