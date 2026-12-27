#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTUREINTERACTIONPOLICY_H
#define TOOLS3000_CAPTURE_CAPTUREINTERACTIONPOLICY_H

#include "capture/core/CaptureState.h"
#include "core/utils/WinUtils.h"
#include <algorithm>
#include <cctype>
#include <cmath>
#include <filesystem>
#include <optional>
#include <string>
#include <string_view>

namespace tools3000::capture {

/// 纯静态安全 URL 提取器：仅放行规范的 http:// 或 https:// 网页链接，
/// 严格拦截 javascript:/file:/cmd:/控制字符/空白注入，保障扫码一键打开链接 100% 安全。
inline std::string extractSafeHttpUrl(std::string_view raw) {
    size_t s = 0;
    while (s < raw.size() && std::isspace(static_cast<unsigned char>(raw[s]))) ++s;
    size_t e = raw.size();
    while (e > s && std::isspace(static_cast<unsigned char>(raw[e - 1]))) --e;
    const std::string_view trimmed = raw.substr(s, e - s);
    if (trimmed.size() < 10u || trimmed.size() > 2048u) {
        return {};
    }

    auto startsWithIgnoreCase = [](std::string_view sv, std::string_view prefix) noexcept -> bool {
        if (sv.size() < prefix.size()) return false;
        for (size_t i = 0; i < prefix.size(); ++i) {
            const unsigned char c = static_cast<unsigned char>(sv[i]);
            const char lc = (c >= 'A' && c <= 'Z') ? static_cast<char>(c - 'A' + 'a') : static_cast<char>(c);
            if (lc != prefix[i]) return false;
        }
        return true;
    };

    size_t schemeLen = 0;
    if (startsWithIgnoreCase(trimmed, "https://")) {
        schemeLen = 8u;
    } else if (startsWithIgnoreCase(trimmed, "http://")) {
        schemeLen = 7u;
    } else {
        return {};
    }

    // 禁止控制字符、空白符、双引号、尖括号与反斜杠
    for (unsigned char ch : trimmed) {
        if (ch <= 0x20u || ch == 0x7Fu || ch == '"' || ch == '<' || ch == '>' || ch == '\\') {
            return {};
        }
    }

    // 校验主机段非空且包含合法域名/IP 字符（不含孤立前导点、用户凭据或空主机）
    const std::string_view rest = trimmed.substr(schemeLen);
    const size_t hostEnd = rest.find_first_of("/?#");
    const std::string_view authority = (hostEnd == std::string_view::npos) ? rest : rest.substr(0, hostEnd);
    if (authority.empty() || authority.front() == '.' || authority.front() == ':' ||
        authority.find('@') != std::string_view::npos) {
        return {};
    }
    const size_t colonPos = authority.find(':');
    const std::string_view host = (colonPos == std::string_view::npos) ? authority : authority.substr(0, colonPos);
    if (host.empty()) {
        return {};
    }
    const bool hasDot = host.find('.') != std::string_view::npos;
    const bool isLocalhost = (host == "localhost" || host == "LOCALHOST");
    if (!hasDot && !isLocalhost) {
        return {};
    }
    return std::string(trimmed);
}

/// 生成单行净化后的二维码摘要文本（折叠换行与控制符，避免单行胶囊绘制错乱）
inline std::string sanitizeQrPreviewSingleLine(std::string_view raw, size_t maxBytes = 120u) {
    std::string out;
    out.reserve((std::min)(raw.size(), maxBytes));
    bool prevSpace = false;
    for (unsigned char ch : raw) {
        if (ch == '\r' || ch == '\n' || ch == '\t') {
            if (!out.empty() && !prevSpace) {
                out.push_back(' ');
                prevSpace = true;
            }
            continue;
        }
        if (ch < 0x20u || ch == 0x7Fu) {
            continue;
        }
        out.push_back(static_cast<char>(ch));
        prevSpace = (ch == ' ');
        if (out.size() >= maxBytes) break;
    }
    while (!out.empty() && out.back() == ' ') out.pop_back();
    return out;
}

/// 截图标注会话中的鼠标左键双击意图枚举（单一事实源防误退策略）
enum class DoubleClickIntent {
    ConsumeNoOp = 0,              // 安全吞掉消息（工具栏间隙底板、选区外暗色遮罩、终结按钮防重入、多点折线创作态等），绝不退出
    ForwardPointerDown,           // 转发为普通左键按下（滑块预设、尺寸菜单、微晶下拉菜单连续点选）
    RepeatToolbarAction,          // 触发工具栏普通属性按钮连点（如快速连点放大倍率、线宽、颜色、撤销/重做）
    ToggleSelectionCornerRadius,  // 双击选区圆角把手切换直角/圆角
    EditOrSelectMarkupElement,    // 命中已有标注图元或其控制手柄（进入文本重编辑或选中图元）
    BeginAnnotationAtPoint,       // 单击落点型标注工具（序号/文本/放大镜）或关闭双击复制开关时，画布双击继续下笔
    ConfirmSelectionAndCopy,      // 纯框选待命态，或开启智能分型且处于拖拽绘制型工具态时，双击选区空白快速完成截图并复制
};

/// 按标注工具交互动力学精准分型（SSOT）：
/// - 拖拽绘制型工具（返回 true）：真实创作永远是「按下并拖拽」，零位移双击绝不可能在画形状，
///   在开启 doubleClickCopyWhileMarking 时允许双击选区空白（含空心矩形/椭圆透明内部）直接确认复制截图；
/// - 单击落点型工具（返回 false）：序号印章 / 文本 / 放大镜 / 原位改字，点击即生效且高频连点，
///   严格阻断双击复制，绝不误退。
inline constexpr bool isDragDrawnMarkupTool(MarkupTool tool) noexcept {
    switch (tool) {
        case MarkupTool::Rectangle:
        case MarkupTool::Ellipse:
        case MarkupTool::Arrow:
        case MarkupTool::Line:
        case MarkupTool::Pen:
        case MarkupTool::Highlight:
        case MarkupTool::Mosaic:
        case MarkupTool::Blur:
        case MarkupTool::Inpaint:
        case MarkupTool::Spotlight:
        case MarkupTool::Watermark:
        case MarkupTool::Eraser:
            return true;
        case MarkupTool::Text:
        case MarkupTool::Magnifier:
        case MarkupTool::Number:
        case MarkupTool::TextReplace:
        default:
            return false;
    }
}

/// 计算单次落笔手势在文档坐标系下的最大轴向跨度（结合起终点与自由轨迹点包围盒，避免绕圈回起点被误判为零位移）
inline int computeMarkupGestureMaxSpan(
    POINT startDocPt,
    POINT endDocPt,
    const std::vector<cv::Point>& penPoints) noexcept {
    int span = (std::max)(
        std::abs(static_cast<int>(endDocPt.x - startDocPt.x)),
        std::abs(static_cast<int>(endDocPt.y - startDocPt.y)));
    if (!penPoints.empty()) {
        int minX = penPoints.front().x;
        int maxX = minX;
        int minY = penPoints.front().y;
        int maxY = minY;
        for (const auto& pt : penPoints) {
            minX = (std::min)(minX, pt.x);
            maxX = (std::max)(maxX, pt.x);
            minY = (std::min)(minY, pt.y);
            maxY = (std::max)(maxY, pt.y);
        }
        span = (std::max)(span, (std::max)(maxX - minX, maxY - minY));
    }
    return span;
}

/// 判定 WM_LBUTTONDBLCLK 是否与紧邻第一击的零/微位移落笔副作用匹配（时间窗口与空间容差双重约束）
inline bool isMatchingFirstClickMarkupArtifact(
    const CaptureState::FirstClickMarkupArtifact& artifact,
    POINT dblClickScreenPt,
    DWORD nowTickMs,
    DWORD doubleClickTimeMs,
    int maxDistX,
    int maxDistY) noexcept {
    if (!artifact.active) {
        return false;
    }
    const DWORD elapsed = nowTickMs - artifact.timestampMs;
    const DWORD safeWindow = (doubleClickTimeMs > 0u) ? doubleClickTimeMs : 500u;
    if (elapsed > safeWindow) {
        return false;
    }
    const int dx = std::abs(static_cast<int>(dblClickScreenPt.x - artifact.screenPt.x));
    const int dy = std::abs(static_cast<int>(dblClickScreenPt.y - artifact.screenPt.y));
    return dx <= (std::max)(4, maxDistX) && dy <= (std::max)(4, maxDistY);
}

/// 在执行双击确认复制前，彻底取消所有未完成的瞬态绘制草稿，并原子回滚第一击误落下的幽灵微点图元，
/// 确保 100% 不会把 1px 噪点、单点荧光/马赛克圆斑、空文本框或直线单点草稿烤进最终截图。
/// @return 若确实清理了草稿或回滚了幽灵图元返回 true
inline bool cleanupFirstClickArtifactsBeforeConfirm(
    CaptureState& state,
    uint32_t ghostElementIdToRollback) {
    bool mutated = false;

    if (state.isMarking || state.isDrawingMultiPointLine || !state.penPoints.empty() ||
        state.isTextMarkupStreaming || !state.liveTextMarkupPreviewSpans.empty()) {
        state.isMarking = false;
        state.isDrawingMultiPointLine = false;
        state.multiPointDocVertices.clear();
        state.penPoints.clear();
        state.isTextMarkupStreaming = false;
        state.liveTextMarkupPreviewSpans.clear();
        mutated = true;
    }
    state.isManipulating = false;
    state.hasManipulateStartElement = false;
    state.hasManipulateSnapshot = false;
    state.isSelectingText = false;
    state.isErasingStroke = false;
    state.hasEraserSnapshot = false;
    state.eraserMutated = false;
    state.hasLastEraserPt = false;
    state.dragHandle = HitArea::None;
    state.firstClickMarkupArtifact.reset();

    if (ghostElementIdToRollback != 0u) {
        if (state.activeElement && state.activeElement->id == ghostElementIdToRollback) {
            state.activeElement->isActive = false;
            state.activeElement->isEditing = false;
            state.activeElement = nullptr;
        }
        const auto& elems = state.markup.elements();
        if (!elems.empty() && elems.back() && elems.back()->id == ghostElementIdToRollback) {
            if (state.markup.canUndo()) {
                state.markup.undo();
                state.activeElement = nullptr;
                mutated = true;
            } else {
                state.markup.removeElement(ghostElementIdToRollback);
                state.activeElement = nullptr;
                mutated = true;
            }
        } else if (state.markup.getElementById(ghostElementIdToRollback) != nullptr) {
            state.markup.removeElement(ghostElementIdToRollback);
            state.activeElement = nullptr;
            mutated = true;
        }
    }

    if (state.activeElement &&
        state.activeElement->tool == MarkupTool::Text &&
        state.activeElement->text.empty()) {
        const uint32_t emptyTextId = state.activeElement->id;
        state.activeElement = nullptr;
        state.markup.removeElement(emptyTextId);
        mutated = true;
    }

    if (state.state.load() == OverlayState::Marking) {
        state.state = OverlayState::Selected;
    }
    return mutated;
}

inline bool isPointInsideRectF(POINT pt, const D2D1_RECT_F& rc) noexcept {
    if (rc.right <= rc.left || rc.bottom <= rc.top) return false;
    const float px = static_cast<float>(pt.x);
    const float py = static_cast<float>(pt.y);
    return px >= rc.left && px <= rc.right && py >= rc.top && py <= rc.bottom;
}

inline bool isTerminalToolbarCommand(ToolbarCommand cmd) noexcept {
    switch (cmd) {
        case ToolbarCommand::Confirm:
        case ToolbarCommand::Copy:
        case ToolbarCommand::QuickSave:
        case ToolbarCommand::Cancel:
        case ToolbarCommand::ExtractText:
        case ToolbarCommand::Translate:
        case ToolbarCommand::PinWindow:
        case ToolbarCommand::ScrollCapture:
        case ToolbarCommand::StartRecord:
        case ToolbarCommand::RecordStartConfirm:
            return true;
        default:
            return false;
    }
}

/// 工具栏动作按钮到交付完成动作的单一事实源路由（支持左键与右键双通道语义）
/// Keep the persisted QuickSave command ID for the Save As / Quick Save button.
inline std::optional<CaptureCompletionAction> resolveToolbarCompletionAction(
    ToolbarCommand cmd, bool isRightClick) noexcept {
    if (cmd == ToolbarCommand::QuickSave)
        return isRightClick ? CaptureCompletionAction::QuickSave : CaptureCompletionAction::SaveAs;
    if (isRightClick) return std::nullopt;
    switch (cmd) {
        case ToolbarCommand::Copy:
            return CaptureCompletionAction::Copy;
        case ToolbarCommand::Confirm:
            return CaptureCompletionAction::Default;
        case ToolbarCommand::PinWindow:
            return CaptureCompletionAction::Pin;
        default:
            return std::nullopt;
    }
}

/// 截图默认保存目录解析策略（单一事实源）
/// 优先使用非空 `/capture/saveDirectory`，其次兼容旧键 `/capture/savePath`，
/// 若两者皆为空（或仅含空白字符），自动回退至 `<appDataDir>/Screenshots`。
inline std::filesystem::path resolveCaptureSaveDirectoryPath(
    std::string_view configuredSaveDirectory,
    std::string_view configuredSavePath,
    const std::filesystem::path& appDataDir) {
    auto trimAsciiSpace = [](std::string_view sv) noexcept {
        while (!sv.empty() && (sv.front() == ' ' || sv.front() == '\t' || sv.front() == '\r' || sv.front() == '\n')) {
            sv.remove_prefix(1);
        }
        while (!sv.empty() && (sv.back() == ' ' || sv.back() == '\t' || sv.back() == '\r' || sv.back() == '\n')) {
            sv.remove_suffix(1);
        }
        return sv;
    };

    const std::string_view primary = trimAsciiSpace(configuredSaveDirectory);
    if (!primary.empty()) {
        return std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(std::string(primary)));
    }
    const std::string_view legacy = trimAsciiSpace(configuredSavePath);
    if (!legacy.empty()) {
        return std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(std::string(legacy)));
    }
    return appDataDir / L"Screenshots";
}

/// 判定双击事件的唯一权威路由策略，彻底阻断标注创作或点击工具栏时误触发自动保存退出
inline DoubleClickIntent resolveDoubleClickIntent(
    const CaptureState& state,
    POINT pt,
    bool inSelection,
    HitArea selBoxHit,
    bool hitAnyMarkupElement,
    const ToolbarButton* hitButton) noexcept {

    // 1. 弹出式滑块、尺寸单位菜单、二维码结果浮窗、微晶下拉菜单优先响应连续点击
    if (const auto* qr = state.activePopupAs<QrResultPopupState>();
        qr && isPointInsideRectF(pt, qr->panelRect)) {
        return DoubleClickIntent::ConsumeNoOp;
    }
    if (const auto* sl = state.activePopupAs<SliderPopupState>();
        sl && sl->type != SliderPopupType::None && isPointInsideRectF(pt, sl->popupRect)) {
        return DoubleClickIntent::ForwardPointerDown;
    }
    if (const auto* sz = state.activePopupAs<SizeMenuPopupState>();
        sz && isPointInsideRectF(pt, sz->rect)) {
        return DoubleClickIntent::ForwardPointerDown;
    }
    if (const auto* ar = state.activePopupAs<AspectRatioPopupState>();
        ar && isPointInsideRectF(pt, ar->panelRect)) {
        return DoubleClickIntent::ForwardPointerDown;
    }
    if (isPointInsideRectF(pt, state.sizeHudRect) ||
        (!state.detectedQrText.empty() && isPointInsideRectF(pt, state.qrChipRect))) {
        return DoubleClickIntent::ConsumeNoOp;
    }
    if (const auto* dm = state.activePopupAs<DropdownMenuState>();
        dm && dm->type != DropdownType::None &&
        (isPointInsideRectF(pt, dm->menuRect) ||
         isPointInsideRectF(pt, dm->childMenuRect))) {
        return DoubleClickIntent::ForwardPointerDown;
    }

    // 2. 工具栏按钮与悬浮微晶玻璃底板绝对豁免，严禁穿透到底层触发自动保存退出
    if (hitButton != nullptr) {
        return isTerminalToolbarCommand(hitButton->command)
            ? DoubleClickIntent::ConsumeNoOp
            : DoubleClickIntent::RepeatToolbarAction;
    }
    const auto* sub = state.activePopupAs<SubmenuPopupState>();
    if (isPointInsideRectF(pt, state.primaryToolbarRect) ||
        isPointInsideRectF(pt, state.secondaryToolbarRect) ||
        isPointInsideRectF(pt, state.selectionSideRect) ||
        (sub && sub->type != SubmenuType::None && isPointInsideRectF(pt, sub->rect))) {
        return DoubleClickIntent::ConsumeNoOp;
    }

    // 3. 选区圆角把手双击切换；选区外暗色遮罩与选区边缘缩放手柄绝对禁止触发退出
    if (selBoxHit == HitArea::CornerRadius) {
        return DoubleClickIntent::ToggleSelectionCornerRadius;
    }
    if (!inSelection || (selBoxHit != HitArea::None && selBoxHit != HitArea::Body)) {
        return DoubleClickIntent::ConsumeNoOp;
    }

    // 4. 命中当前激活图元手柄或画布已有图元：进入编辑/选中
    if (hitAnyMarkupElement) {
        return DoubleClickIntent::EditOrSelectMarkupElement;
    }

    // 4.5 多点折线创作态与文本编辑态绝对保护，严禁误退
    if (state.isDrawingMultiPointLine) {
        return DoubleClickIntent::ConsumeNoOp;
    }
    if (state.activeElement && state.activeElement->isEditing) {
        return DoubleClickIntent::BeginAnnotationAtPoint;
    }

    // 5. 标注创作态按工具交互动力学精准分型：
    //    - 若用户关闭 doubleClickCopyWhileMarking，完整保留原有保守策略（任意标注工具激活态下双击不复制退出）；
    //    - 若开启 doubleClickCopyWhileMarking：
    //      * 单击落点型工具（序号 / 文本 / 放大镜 / 原位改字）：高频连点，严格阻断双击复制；
    //      * 拖拽绘制型工具（矩形 / 椭圆 / 箭头 / 直线 / 画笔 / 荧光笔 / 马赛克 / 模糊 / 消除 / 聚光灯 / 水印 / 橡皮擦）：
    //        零位移双击绝非绘制形状，直接放行进入快速确认复制！
    if (state.isMarkupToolActive) {
        if (!state.doubleClickCopyWhileMarking || !isDragDrawnMarkupTool(state.currentTool)) {
            return DoubleClickIntent::BeginAnnotationAtPoint;
        }
    }

    // 6. 纯框选待命态，或开启智能分型且激活拖拽绘制型标注工具时，双击选区空白处快速确认截图并复制
    return DoubleClickIntent::ConfirmSelectionAndCopy;
}

/// 首次框选或单击吸附选区完成（松手）后的即时动作裁决结果 (SSOT)
enum class SelectionReleaseAction : uint8_t {
    StayOnToolbar = 0,       // 默认停留工具栏态
    CopyAndExit = 1,         // 立即复制到剪贴板并退出（同步遵循自动保存开关）
    PinImmediate = 2,        // 立即生成桌面贴图并退出
    EnterCollage = 3,        // 按住 Ctrl 逃生阀：直接进入多区拼图态
    OcrImmediate = 4,        // 立即执行 OCR 识字并退出
    TranslateImmediate = 5,  // 立即执行选区原位翻译并退出
};

/// 唯一权威裁决函数：根据配置、运行模式、逃生修饰键与业务隔离边界计算首次选区松手动作
inline SelectionReleaseAction resolveSelectionReleaseAction(
    std::string_view configuredAction,
    OverlayMode mode,
    bool hasCustomImageCallback,
    bool isLongImageMode,
    bool isEditingPinned,
    bool altHeld,
    bool ctrlHeld,
    bool allowAutoConfirmCustomCallback = false) noexcept {
    // 严格豁免：录屏选区、未显式开启 autoConfirmOnRelease 的自定义回调、长图编辑、贴图二次编辑绝不触发即时退出
    if (mode != OverlayMode::Screenshot ||
        (hasCustomImageCallback && !allowAutoConfirmCustomCallback) ||
        isLongImageMode ||
        isEditingPinned) {
        return SelectionReleaseAction::StayOnToolbar;
    }
    SelectionReleaseAction target = SelectionReleaseAction::StayOnToolbar;
    if (configuredAction == "copy") {
        target = SelectionReleaseAction::CopyAndExit;
    } else if (configuredAction == "pin") {
        target = SelectionReleaseAction::PinImmediate;
    } else if (configuredAction == "ocr") {
        target = SelectionReleaseAction::OcrImmediate;
    } else if (configuredAction == "translate") {
        target = SelectionReleaseAction::TranslateImmediate;
    } else {
        return SelectionReleaseAction::StayOnToolbar;
    }
    // 逃生阀 1：按住 Alt 临时停留在工具栏精修
    if (altHeld) {
        return SelectionReleaseAction::StayOnToolbar;
    }
    // 逃生阀 2：按住 Ctrl 直接武装多区拼图（防封死连截路径）
    if (ctrlHeld) {
        return SelectionReleaseAction::EnterCollage;
    }
    return target;
}

/// 解析 SelectionReleaseAction::CopyAndExit 对应的底层完成动作 (SSOT)：
/// - 常规截屏松手即复制（无自定义回调）：走 CaptureCompletionAction::Copy（强制复制原图并遵循自动保存开关）；
/// - 显式开启松手直达的自定义图像回调（如框选多模态动作流）：走 CaptureCompletionAction::Default，
///   严格遵守 options.copyToClipboard=false / saveToFile=false / recordHistory=false，
///   立即收起覆盖层并触发 onImageCaptured，绝不将原始截图覆写到剪贴板或误弹「截图已复制」提示。
inline constexpr CaptureCompletionAction resolveCopyAndExitCompletionAction(
    bool hasCustomImageCallback,
    bool allowAutoConfirmCustomCallback) noexcept {
    return (hasCustomImageCallback && allowAutoConfirmCustomCallback)
        ? CaptureCompletionAction::Default
        : CaptureCompletionAction::Copy;
}

/// 专项直达框选模式下判断是否应把松手时的 Alt 视为主动「停工具栏微调」逃生舱 (SSOT)：
/// 若用户在拖框开始前就按着 Alt（例如刚按 Alt+... 全局热键触发 OCR/动作流尚未完全松开），
/// 不误判为逃生舱；仅当在拖框过程中新按下 Alt 时才停留在工具栏精修。
inline constexpr bool shouldTreatAltAsReleaseEscapeHatch(
    bool altDownNow,
    bool altHeldAtDragStart,
    bool isDirectRegionAction) noexcept {
    if (!altDownNow) {
        return false;
    }
    return isDirectRegionAction ? !altHeldAtDragStart : true;
}

/// 专项直达框选模式下「极小位移误单击吸附窗口」防 4K 整屏误扫护栏 (SSOT)：
/// 显式拖拽（任意大小）永远直达交付；极小位移误单击若吸附到占满单屏 >=85% 的整屏/桌面，
/// 不自动发起整屏 OCR，改为留在工具栏供确认或重框；单击正常局部控件/卡片/中小弹窗仍零停顿直达。
inline constexpr bool shouldAutoConfirmDirectClickSnap(
    int regionW,
    int regionH,
    int monitorW,
    int monitorH,
    bool isDirectRegionAction) noexcept {
    if (!isDirectRegionAction || monitorW <= 0 || monitorH <= 0) {
        return true;
    }
    const bool coversAlmostEntireMonitor =
        (static_cast<int64_t>(regionW) * 100 >= static_cast<int64_t>(monitorW) * 85) &&
        (static_cast<int64_t>(regionH) * 100 >= static_cast<int64_t>(monitorH) * 85);
    return !coversAlmostEntireMonitor;
}

/// 选区已确立且无展开弹窗/激活图元/激活工具时，鼠标右键的唯一权威裁决 (SSOT)
enum class SelectedRightClickAction : uint8_t {
    ResetSelection = 0,  // 普通截图/录屏选区：清空选区回到 Selecting 态不解冻重选
    KeepSelection = 1,   // 长图裁切精修模式：保持浏览裁切态，绝不清空长图或标注
    CancelOverlay = 2,   // 贴图二次编辑模式（模态/非模态）：干净退出二次编辑并恢复原贴图，严禁切回 Selecting 触发黑幕
};

inline constexpr SelectedRightClickAction resolveSelectedRightClickAction(
    bool isLongImageMode,
    bool isEditingPinned,
    bool isModelessPinEdit) noexcept {
    if (isLongImageMode) {
        return SelectedRightClickAction::KeepSelection;
    }
    if (isModelessPinEdit || isEditingPinned) {
        return SelectedRightClickAction::CancelOverlay;
    }
    return SelectedRightClickAction::ResetSelection;
}

/// 智能计算零遮挡引出式放大镜的最佳空白区透镜圆心（8 向净空评分，斜向黄金角度优先且确保透镜不超出选区边界）
inline cv::Point computeSmartMagnifierCalloutCenter(
    cv::Point srcPt, int lensRadius, float zoomScale, int selW, int selH, float dpiScale) noexcept {
    const float dpi = dpiScale > 0.0f ? dpiScale : 1.0f;
    const int r = (std::max)(20, lensRadius);
    const float z = std::clamp(zoomScale, 1.1f, 8.0f);
    const int srcRingR = std::clamp(static_cast<int>(std::lround(r / z)), 8, (std::max)(10, (r * 2) / 3));
    const double idealDist = static_cast<double>(r + srcRingR) + 24.0 * static_cast<double>(dpi);
    const int margin = static_cast<int>(std::lround(6.0f * dpi));

    auto clampLensX = [&](int x) {
        const int lo = r + margin;
        const int hi = selW - r - margin;
        return (lo <= hi) ? std::clamp(x, lo, hi) : (selW / 2);
    };
    auto clampLensY = [&](int y) {
        const int lo = r + margin;
        const int hi = selH - r - margin;
        return (lo <= hi) ? std::clamp(y, lo, hi) : (selH / 2);
    };

    struct CandidateDir { double ux; double uy; double preferenceBonus; };
    static constexpr CandidateDir kDirs[] = {
        { 0.78, -0.62, 18.0}, // 右上（第一黄金位：同时避开同行文字与上下紧邻行）
        { 0.78,  0.62, 16.0}, // 右下
        {-0.78, -0.62, 14.0}, // 左上
        {-0.78,  0.62, 12.0}, // 左下
        { 1.00,  0.00,  6.0}, // 正右
        {-1.00,  0.00,  4.0}, // 正左
        { 0.00, -1.00,  2.0}, // 正上
        { 0.00,  1.00,  0.0}, // 正下
    };

    cv::Point bestPt(clampLensX(srcPt.x + static_cast<int>(std::lround(idealDist * 0.78))),
                     clampLensY(srcPt.y - static_cast<int>(std::lround(idealDist * 0.62))));
    double bestScore = -1e18;

    for (const auto& dir : kDirs) {
        const int rawX = srcPt.x + static_cast<int>(std::lround(dir.ux * idealDist));
        const int rawY = srcPt.y + static_cast<int>(std::lround(dir.uy * idealDist));
        const int cx = clampLensX(rawX);
        const int cy = clampLensY(rawY);
        const double actualDist = std::hypot(static_cast<double>(cx - srcPt.x),
                                             static_cast<double>(cy - srcPt.y));
        const double clampPenalty = std::hypot(static_cast<double>(cx - rawX),
                                               static_cast<double>(cy - rawY)) * 1.35;
        const double nonOverlapBonus = (actualDist >= static_cast<double>(r + srcRingR + 6)) ? 500.0 : 0.0;
        const double score = nonOverlapBonus + actualDist - clampPenalty + dir.preferenceBonus;
        if (score > bestScore) {
            bestScore = score;
            bestPt = cv::Point(cx, cy);
        }
    }
    return bestPt;
}

/// 解析计算从中心沿单位方向向量 (ux, uy) 到椭圆 (rx, ry) 或圆角矩形外轮廓的精确径向距离（用于引线零穿透接驳）
inline float computeLoupeBoundaryDistance(
    float ux, float uy, float rx, float ry, float cornerRadius, bool isRoundedSquare) noexcept {
    const float safeRx = (std::max)(1.0f, rx);
    const float safeRy = (std::max)(1.0f, ry);
    const float ax = std::abs(ux);
    const float ay = std::abs(uy);
    if (!isRoundedSquare) {
        const float nx = ax / safeRx;
        const float ny = ay / safeRy;
        const float denom = std::hypot(nx, ny);
        return (denom > 1e-6f) ? (1.0f / denom) : (std::min)(safeRx, safeRy);
    }
    const float maxC = (std::min)(safeRx, safeRy);
    const float c = std::clamp(cornerRadius, 0.0f, maxC);
    const float bx = safeRx - c;
    const float by = safeRy - c;
    if (ax > 1e-5f) {
        const float tx = safeRx / ax;
        if (tx * ay <= by + 1e-4f) return tx;
    }
    if (ay > 1e-5f) {
        const float ty = safeRy / ay;
        if (ty * ax <= bx + 1e-4f) return ty;
    }
    const float p = bx * ax + by * ay;
    const float cross = bx * ay - by * ax;
    const float disc = (std::max)(0.0f, c * c - cross * cross);
    return p + std::sqrt(disc);
}

inline float computeLoupeBoundaryDistance(
    float ux, float uy, float halfRadius, float cornerRadius, bool isRoundedSquare) noexcept {
    return computeLoupeBoundaryDistance(ux, uy, halfRadius, halfRadius, cornerRadius, isRoundedSquare);
}

/// 解析放大镜图元的实际透镜圆心（兼容同心原位与引出分离两种形态）
inline cv::Point resolveMagnifierLensCenter(const MarkupElement& elem) noexcept {
    if (!elem.hasLeaderArrow && elem.endPt.x == 0 && elem.endPt.y == 0 &&
        (elem.startPt.x != 0 || elem.startPt.y != 0)) {
        return elem.startPt;
    }
    return elem.endPt;
}

/// 判定选区局部坐标点是否处于指定放大镜图元的交互编辑热区内（含椭圆/圆透镜本体、外接框全部 8 向缩放控制点、右上引出靶心与源中心靶点）
inline bool isPointNearMagnifierEditZone(const MarkupElement& elem, cv::Point localPt, float dpiScale) noexcept {
    if (elem.tool != MarkupTool::Magnifier) {
        return false;
    }
    const float dpi = (dpiScale > 0.0f) ? dpiScale : ((elem.dpiScale > 0.0f) ? elem.dpiScale : 1.0f);
    const cv::Point lc = resolveMagnifierLensCenter(elem);
    const int rx = elem.effectiveMagnifierRx();
    const int ry = elem.effectiveMagnifierRy();
    const int pad = static_cast<int>(std::lround(16.0f * dpi));

    // 覆盖透镜外接矩形及四角/四边中点全部 8 向缩放手柄与引出靶心手柄
    if (localPt.x >= lc.x - rx - pad && localPt.x <= lc.x + rx + pad &&
        localPt.y >= lc.y - ry - pad && localPt.y <= lc.y + ry + pad) {
        return true;
    }

    // 引出分离形态下同步覆盖被放大源中心靶点热区
    const bool isOffset = std::hypot(static_cast<double>(lc.x - elem.startPt.x),
                                     static_cast<double>(lc.y - elem.startPt.y)) > 8.0;
    if (isOffset) {
        const double srcPad = 24.0 * static_cast<double>(dpi);
        if (std::hypot(static_cast<double>(localPt.x - elem.startPt.x),
                       static_cast<double>(localPt.y - elem.startPt.y)) <= srcPad) {
            return true;
        }
    }
    return false;
}

/// 查找当前选区局部坐标下悬停命中的已有放大镜图元（激活图元优先，其次按图层倒序自顶向下匹配）
inline MarkupElement* findHoveredMagnifierElement(const CaptureState& state, cv::Point localPt) noexcept {
    const float dpi = (state.dpiScale > 0.0f) ? state.dpiScale : 1.0f;
    if (state.activeElement && state.activeElement->isActive &&
        state.activeElement->tool == MarkupTool::Magnifier) {
        if (state.activeElement->hitTestEx(localPt) != HitArea::None ||
            isPointNearMagnifierEditZone(*state.activeElement, localPt, dpi)) {
            return state.activeElement;
        }
    }
    const auto& elems = state.markup.elements();
    for (auto it = elems.rbegin(); it != elems.rend(); ++it) {
        MarkupElement* elem = it->get();
        if (!elem || elem->tool != MarkupTool::Magnifier) continue;
        if (elem->hitTestEx(localPt) != HitArea::None ||
            isPointNearMagnifierEditZone(*elem, localPt, dpi)) {
            return elem;
        }
    }
    return nullptr;
}

/// 判定光标是否靠近选区外框的 8 向拉伸手柄或四角圆角调节手柄
inline bool isPointNearSelectionControlHandles(const CaptureState& state, POINT pt) noexcept {
    const float sx1 = static_cast<float>((std::min)(state.dragStart.x, state.dragEnd.x));
    const float sy1 = static_cast<float>((std::min)(state.dragStart.y, state.dragEnd.y));
    const float sx2 = static_cast<float>((std::max)(state.dragStart.x, state.dragEnd.x));
    const float sy2 = static_cast<float>((std::max)(state.dragStart.y, state.dragEnd.y));
    if (sx2 - sx1 < 4.0f || sy2 - sy1 < 4.0f) return false;

    const float dpi = (state.dpiScale > 0.0f) ? state.dpiScale : 1.0f;
    const float hitR = 12.0f * dpi;
    const float mx = 0.5f * (sx1 + sx2);
    const float my = 0.5f * (sy1 + sy2);
    const D2D1_POINT_2F handles[8] = {
        {sx1, sy1}, {mx, sy1}, {sx2, sy1}, {sx2, my},
        {sx2, sy2}, {mx, sy2}, {sx1, sy2}, {sx1, my}
    };
    const float px = static_cast<float>(pt.x);
    const float py = static_cast<float>(pt.y);
    for (const auto& h : handles) {
        if (std::abs(px - h.x) <= hitR && std::abs(py - h.y) <= hitR) {
            return true;
        }
    }
    return false;
}

/// 判定是否应自动隐藏跟随光标的动态放大镜预览：
/// 当光标悬停在已有放大镜（含 8 向缩放控制点与源环）、其他已有标注图元或选区控制手柄上时立即退避隐藏，
/// 完整无遮挡露出图元与编辑手柄；光标移回空白画布时返回 false 恢复连续标注预览。
inline bool shouldSuppressDynamicMagnifierPreview(const CaptureState& state, POINT pt) noexcept {
    if (state.isDrawingMultiPointLine) {
        return true;
    }
    if (isPointNearSelectionControlHandles(state, pt)) {
        return true;
    }
    const int sx1 = (std::min)(state.dragStart.x, state.dragEnd.x);
    const int sy1 = (std::min)(state.dragStart.y, state.dragEnd.y);
    const cv::Point localPt(pt.x - sx1, pt.y - sy1);

    if (findHoveredMagnifierElement(state, localPt) != nullptr) {
        return true;
    }
    const float markupHandleScale = state.resolveMarkupHandleScale();
    if (state.activeElement && state.activeElement->isActive &&
        state.activeElement->hitTestEx(localPt, 5, markupHandleScale) != HitArea::None) {
        return true;
    }
    if (state.markup.getElementAtEx(localPt, 5, markupHandleScale).element != nullptr) {
        return true;
    }
    return false;
}

/// 直线工具多点连续点击折线 / 美感曲线状态机策略中枢（单一事实源，供 CaptureInput 与离线单测共用）
struct MultiPointLinePolicy {
    static void startFromFirstClick(CaptureState& state, POINT firstDocPt) {
        state.isDrawingMultiPointLine = true;
        state.multiPointDocVertices.clear();
        state.multiPointDocVertices.push_back(firstDocPt);
        state.markupStart = firstDocPt;
        state.markupEnd = firstDocPt;
        state.isMarking = true;
        state.state = OverlayState::Marking;
    }

    /// 追加下一个点击锚点；若点击在起点磁吸圈内 (>=3 点) 自动闭合并返回 true 表示应立即收尾提交
    static bool appendVertexOrCloseLoop(CaptureState& state, POINT rawDocPt, bool shiftSnap45) {
        POINT nextDocPt = rawDocPt;
        if (!state.multiPointDocVertices.empty() && shiftSnap45) {
            const POINT refPt = state.multiPointDocVertices.back();
            const double dx = static_cast<double>(nextDocPt.x - refPt.x);
            const double dy = static_cast<double>(nextDocPt.y - refPt.y);
            const double dist = std::hypot(dx, dy);
            if (dist >= 1.0) {
                const double angle = std::atan2(dy, dx);
                constexpr double step = 3.14159265358979323846 / 4.0;
                const double snappedAngle = std::round(angle / step) * step;
                nextDocPt.x = static_cast<LONG>(std::lround(refPt.x + dist * std::cos(snappedAngle)));
                nextDocPt.y = static_cast<LONG>(std::lround(refPt.y + dist * std::sin(snappedAngle)));
            }
        }
        const double effScale = state.dpiScale > 0.0f ? static_cast<double>(state.dpiScale) : 1.0;
        if (state.multiPointDocVertices.size() >= 3) {
            const POINT firstPt = state.multiPointDocVertices.front();
            if (std::hypot(static_cast<double>(nextDocPt.x - firstPt.x),
                           static_cast<double>(nextDocPt.y - firstPt.y)) <= 10.0 * effScale) {
                state.multiPointDocVertices.push_back(firstPt);
                state.markupEnd = firstPt;
                return true;
            }
        }
        if (state.multiPointDocVertices.empty() ||
            std::hypot(static_cast<double>(nextDocPt.x - state.multiPointDocVertices.back().x),
                       static_cast<double>(nextDocPt.y - state.multiPointDocVertices.back().y)) >= 2.0) {
            state.multiPointDocVertices.push_back(nextDocPt);
        }
        state.markupEnd = nextDocPt;
        return false;
    }

    /// 撤回上一个锚点；若锚点已清空则返回 true 表示退出多点草稿态
    static bool popLastVertex(CaptureState& state) noexcept {
        if (!state.multiPointDocVertices.empty()) {
            state.multiPointDocVertices.pop_back();
        }
        return state.multiPointDocVertices.empty();
    }

    static void applyCurveModeButton(CaptureState& state, int buttonIntParam) noexcept {
        if (buttonIntParam == 1) {
            state.currentSmoothCurve = false;
        } else if (buttonIntParam == 2) {
            state.currentSmoothCurve = true;
        } else {
            state.currentSmoothCurve = !state.currentSmoothCurve;
        }
    }
};

/// 判定某类标注图元是否支持通过滚轮调节其视觉属性（粗细 / 字号 / 块大小 / 暗度 / 倍率）
inline bool supportsWheelAttributeAdjustment(MarkupTool tool) noexcept {
    switch (tool) {
        case MarkupTool::Rectangle:
        case MarkupTool::Ellipse:
        case MarkupTool::Line:
        case MarkupTool::Arrow:
        case MarkupTool::Pen:
        case MarkupTool::Text:
        case MarkupTool::TextReplace:
        case MarkupTool::Number:
        case MarkupTool::Mosaic:
        case MarkupTool::Blur:
        case MarkupTool::Inpaint:
        case MarkupTool::Spotlight:
        case MarkupTool::Watermark:
        case MarkupTool::Magnifier:
            return true;
        case MarkupTool::Highlight:
        default:
            return false;
    }
}

/// 判定某类标注图元是否支持通过 Shift+滚轮 调节圆角半径
inline bool supportsWheelCornerRadiusAdjustment(MarkupTool tool) noexcept {
    return tool == MarkupTool::Rectangle || tool == MarkupTool::Spotlight;
}

/// 计算长图缩放视图下命中选中标注图元的文档像素容差：
/// 保证屏幕上恒定约 11 DIP 舒适瞄准带，并夹紧至 [6, 36] 避免极低倍率误拦截大片画布
inline int computeLongCanvasElementWheelHitPadding(float dpiScale, float longZoom) noexcept {
    const float safeDpi = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    const float safeZoom = std::clamp(longZoom, 0.15f, 4.0f);
    const int docPad = static_cast<int>(std::ceil((11.0f * safeDpi) / safeZoom));
    return std::clamp(docPad, 6, 36);
}

/// 将屏幕客户区坐标无钳制映射为标注画布局部坐标，杜绝长图外侧留白区因边界 clamp 误命中靠边图元
inline cv::Point screenToUnclampedMarkupPoint(const CaptureState& state, POINT screenPt) noexcept {
    const auto doc = state.screenToDoc(static_cast<float>(screenPt.x), static_cast<float>(screenPt.y));
    const int selLeft = (std::min)(state.dragStart.x, state.dragEnd.x);
    const int selTop = (std::min)(state.dragStart.y, state.dragEnd.y);
    return cv::Point(
        static_cast<int>(std::lround(doc.x)) - selLeft,
        static_cast<int>(std::lround(doc.y)) - selTop);
}

/// 判定屏幕坐标是否落在长图模式下“当前已选中”的标注图元之上（不含未选中图元，空心框不拦截内部留白）
inline bool isPointOnActiveLongImageElement(const CaptureState& state, POINT screenPt) noexcept {
    if (!state.isLongImageMode()) {
        return false;
    }
    const MarkupElement* elem = state.activeElement;
    if (!elem || !elem->isActive || !supportsWheelAttributeAdjustment(elem->tool)) {
        return false;
    }
    const auto& stg = state.longCanvas.stageRect;
    if (stg.right > stg.left && stg.bottom > stg.top) {
        if (screenPt.x < stg.left || screenPt.x > stg.right ||
            screenPt.y < stg.top || screenPt.y > stg.bottom) {
            return false;
        }
    }

    const cv::Point localPt = screenToUnclampedMarkupPoint(state, screenPt);
    const int docPad = computeLongCanvasElementWheelHitPadding(state.dpiScale, state.longCanvas.zoom);
    if (elem->hitTestEx(localPt, docPad, state.resolveMarkupHandleScale()) != HitArea::None) {
        return true;
    }
    if (elem->tool == MarkupTool::Magnifier) {
        const float safeDpi = (state.dpiScale > 0.0f) ? state.dpiScale : 1.0f;
        const float safeZoom = std::clamp(state.longCanvas.zoom, 0.15f, 4.0f);
        const float effEditDpi = std::clamp(safeDpi / safeZoom, 1.0f, 3.0f);
        return isPointNearMagnifierEditZone(*elem, localPt, effEditDpi);
    }
    return false;
}

/// 长图编辑模式滚轮路由决策结果（单一事实源）
enum class LongImageWheelRoute {
    ToolbarOrPopupAttribute, // 悬停工具栏或展开滑块：调工具/弹窗属性
    CanvasZoom,              // Ctrl+滚轮：以光标为锚点无级缩放长图画布
    ActiveMagnifier,         // 悬停在已选中的放大镜上：调倍率 / Shift 调半径
    ActiveElementAttribute,  // 悬停在已选中的普通标注上：调粗细/字号/强度/圆角
    CanvasScrollHorizontal,  // Shift+滚轮（非圆角图元或空白处）：横向滚动长图
    CanvasScrollVertical,    // 普通滚轮（空白处或未选中图元）：丝滑上下翻阅长图
};

inline LongImageWheelRoute resolveLongImageWheelRoute(
    const CaptureState& state,
    POINT screenPt,
    bool hasHoveredToolbar,
    bool ctrlDown,
    bool shiftDown) noexcept {
    if (state.isPopupActive<SliderPopupState>() || hasHoveredToolbar) {
        return LongImageWheelRoute::ToolbarOrPopupAttribute;
    }
    if (ctrlDown) {
        return LongImageWheelRoute::CanvasZoom;
    }
    if (isPointOnActiveLongImageElement(state, screenPt)) {
        const MarkupTool activeTool = state.activeElement->tool;
        if (activeTool == MarkupTool::Magnifier) {
            return LongImageWheelRoute::ActiveMagnifier;
        }
        if (shiftDown && !supportsWheelCornerRadiusAdjustment(activeTool)) {
            return LongImageWheelRoute::CanvasScrollHorizontal;
        }
        return LongImageWheelRoute::ActiveElementAttribute;
    }
    return shiftDown
        ? LongImageWheelRoute::CanvasScrollHorizontal
        : LongImageWheelRoute::CanvasScrollVertical;
}

/// 以被选中图元自身当前参数作为滚轮步进基值，防止点选历史细标注时被全局粗细带偏突跳
inline int resolveActiveElementStrokeBaseWidth(
    const MarkupElement& elem, int fallbackStrokeWidth, int maxW) noexcept {
    if (elem.tool == MarkupTool::Mosaic && elem.mosaicBlockSize > 0) {
        return std::clamp(static_cast<int>(std::lround(elem.mosaicBlockSize / 2.0f)), 1, maxW);
    }
    if (elem.tool == MarkupTool::Blur && elem.mosaicBlockSize > 0) {
        return std::clamp(static_cast<int>(std::lround(elem.mosaicBlockSize / 3.0f)), 1, maxW);
    }
    if (elem.tool == MarkupTool::Inpaint && elem.inpaintRadius > 0) {
        return std::clamp(elem.inpaintRadius, 1, maxW);
    }
    if (elem.thickness > 0.0f) {
        return std::clamp(static_cast<int>(std::lround(elem.thickness)), 1, maxW);
    }
    return std::clamp(fallbackStrokeWidth, 1, maxW);
}

enum class WheelAdjustedKind {
    None,
    StrokeWidth,
    StepSize,
    MosaicSize,
    BlurStrength,
    InpaintRadius,
    CornerRadius,
    SpotlightDim,
    TextFontSize,
    TextReplaceFontSize,
    MagnifierScale,
    MagnifierRadius,
    WatermarkSize,
};

struct WheelAdjustmentOutcome {
    WheelAdjustedKind kind = WheelAdjustedKind::None;
    int intValue = 0;
    float floatValue = 0.0f;
};

/// 单一事实源：按“已选中标注元素自身的实际类型”执行单步滚轮属性调节（供 CaptureInput 与单测共用）
inline WheelAdjustmentOutcome applyWheelAdjustmentToActiveElement(
    CaptureState& state,
    MarkupElement& elem,
    int delta,
    bool shiftDown,
    float dpiScale) noexcept {
    WheelAdjustmentOutcome out{};
    if (delta == 0 || !supportsWheelAttributeAdjustment(elem.tool)) {
        return out;
    }
    const float safeDpi = (dpiScale > 0.0f) ? dpiScale : 1.0f;

    if (elem.tool == MarkupTool::Magnifier) {
        if (shiftDown) {
            const int stepPx = (std::max)(4, static_cast<int>(std::lround(6.0f * safeDpi)));
            const int minR = static_cast<int>(std::lround(24.0f * safeDpi));
            const int oldRx = elem.effectiveMagnifierRx();
            const int oldRy = elem.effectiveMagnifierRy();
            const int deltaR = (delta > 0) ? stepPx : -stepPx;
            elem.magnifierRadius = std::clamp(oldRx + deltaR, minR, 420);
            elem.magnifierRadiusY = std::clamp(oldRy + deltaR, minR, 420);
            out.kind = WheelAdjustedKind::MagnifierRadius;
            out.intValue = elem.magnifierRadius;
            return out;
        }
        elem.magnifierScale = std::clamp(
            elem.magnifierScale + ((delta > 0) ? 0.25f : -0.25f), 1.5f, 6.0f);
        state.dynamicMagnifierScale = elem.magnifierScale;
        out.kind = WheelAdjustedKind::MagnifierScale;
        out.floatValue = elem.magnifierScale;
        return out;
    }

    if (shiftDown && supportsWheelCornerRadiusAdjustment(elem.tool)) {
        const float newRad = std::clamp(elem.cornerRadius + static_cast<float>(delta * 2), 0.0f, 40.0f);
        elem.cornerRadius = newRad;
        state.currentElementCornerRadius = newRad;
        out.kind = WheelAdjustedKind::CornerRadius;
        out.intValue = static_cast<int>(std::lround(newRad));
        return out;
    }

    if (elem.tool == MarkupTool::Spotlight) {
        const int curPct = static_cast<int>(std::round(elem.spotlightDimAlpha * 100.0f));
        const int newPct = std::clamp(curPct + delta * 3, 15, 85);
        elem.spotlightDimAlpha = static_cast<float>(newPct) / 100.0f;
        state.currentSpotlightDimAlpha = elem.spotlightDimAlpha;
        out.kind = WheelAdjustedKind::SpotlightDim;
        out.intValue = newPct;
        return out;
    }

    if (elem.tool == MarkupTool::Text) {
        const float elemDpi = resolveElementDpiScale(elem.dpiScale > 0.0f ? elem.dpiScale : safeDpi);
        const float curLogical = resolveLogicalFontSizeFromPhysical(elem.fontSize, elemDpi);
        const float newLogical = std::clamp(std::round(curLogical) + static_cast<float>(delta * 2), 10.0f, 144.0f);
        elem.fontSize = resolvePhysicalFontSizeFromLogical(newLogical, elemDpi);
        elem.textRenderSize = cv::Size(0, 0);
        out.kind = WheelAdjustedKind::TextFontSize;
        out.floatValue = newLogical;
        out.intValue = static_cast<int>(std::lround(newLogical));
        return out;
    }

    if (elem.tool == MarkupTool::TextReplace) {
        const float newPhysSize = std::clamp(
            elem.fontSize + static_cast<float>(delta), 8.0f, 144.0f * safeDpi);
        elem.fontSize = newPhysSize;
        out.kind = WheelAdjustedKind::TextReplaceFontSize;
        out.floatValue = newPhysSize;
        out.intValue = static_cast<int>(std::lround(newPhysSize));
        return out;
    }

    const int maxW = (elem.tool == MarkupTool::Mosaic || elem.tool == MarkupTool::Blur) ? 32 : 28;
    const int baseW = resolveActiveElementStrokeBaseWidth(elem, state.currentStrokeWidth, maxW);
    const int newW = std::clamp(baseW + delta, 1, maxW);
    state.currentStrokeWidth = newW;
    elem.thickness = static_cast<float>(newW);
    if (elem.tool == MarkupTool::Mosaic) {
        elem.mosaicBlockSize = (std::max)(4, newW * 2);
        out.kind = WheelAdjustedKind::MosaicSize;
        out.intValue = elem.mosaicBlockSize;
    } else if (elem.tool == MarkupTool::Blur) {
        elem.mosaicBlockSize = (std::max)(5, newW * 3);
        out.kind = WheelAdjustedKind::BlurStrength;
        out.intValue = elem.mosaicBlockSize;
    } else if (elem.tool == MarkupTool::Inpaint) {
        elem.inpaintRadius = std::clamp(newW, 2, 16);
        out.kind = WheelAdjustedKind::InpaintRadius;
        out.intValue = elem.inpaintRadius;
    } else if (elem.tool == MarkupTool::Watermark) {
        elem.fontSize = std::clamp(12.0f + static_cast<float>(newW) * 1.5f, 12.0f, 64.0f) * safeDpi;
        out.kind = WheelAdjustedKind::WatermarkSize;
        out.intValue = static_cast<int>(std::lround(elem.fontSize / safeDpi));
    } else if (elem.tool == MarkupTool::Number) {
        out.kind = WheelAdjustedKind::StepSize;
        out.intValue = newW;
    } else {
        out.kind = WheelAdjustedKind::StrokeWidth;
        out.intValue = newW;
    }
    return out;
}

[[nodiscard]] inline bool isE2eOrAutomatedTestEnvironment() noexcept {
    if (tools3000::core::WinUtils::isAutomatedTestEnvironment()) {
        return true;
    }
    wchar_t buf[16]{};
    const DWORD len = GetEnvironmentVariableW(L"TOOLS3000_E2E", buf, static_cast<DWORD>(std::size(buf)));
    return len > 0 && len < std::size(buf) && std::wcscmp(buf, L"1") == 0;
}

[[nodiscard]] inline bool isLivePhysicalPrimaryButtonDown() noexcept {
    if (isE2eOrAutomatedTestEnvironment()) {
        return false;
    }
    const int primaryVk = GetSystemMetrics(SM_SWAPBUTTON) ? VK_RBUTTON : VK_LBUTTON;
    return (GetAsyncKeyState(primaryVk) & 0x8000) != 0;
}

/// 判定 WM_MOUSEMOVE 中未携带 MK_LBUTTON 时是否应立即自愈中止拖拽选区 (#580)：
/// 仅当本次拖拽确实由真实物理主键按下发起、且非自动化/E2E 环境、且消息未持左键且队列无待派发 WM_LBUTTONUP 时返回 true；
/// 对 PostMessageW 合成拖拽或 ShortcutHintOverlay/SetCursorPos 引起的合成 WM_MOUSEMOVE(0) 绝不误杀选区拖拽。
[[nodiscard]] inline bool shouldAbortSelectionDragOnMoveWithoutLeftButton(
    bool dragging,
    bool leftButtonHeldInMsg,
    bool hasQueuedLButtonUp,
    bool dragStartedWithPhysicalPrimaryButton,
    bool automatedTestOrE2eEnv) noexcept {
    return dragging &&
           !automatedTestOrE2eEnv &&
           dragStartedWithPhysicalPrimaryButton &&
           !leftButtonHeldInMsg &&
           !hasQueuedLButtonUp;
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTUREINTERACTIONPOLICY_H
